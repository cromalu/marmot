use crate::config::{HttpConfig, WifiConfig};
use crate::error::Error;
use alloc::format;
use alloc::vec::Vec;
use embassy_executor::{SpawnError, Spawner};
use embassy_net::dns::DnsSocket;
use embassy_net::tcp::client::{TcpClient, TcpClientState};
use embassy_net::{Runner, Stack};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::channel::{Channel, Receiver, Sender};
use embassy_time::{Duration, Timer, WithTimeout};
use esp_hal::peripherals::WIFI;
use esp_hal::rng::Rng;
use esp_radio::wifi::scan::ScanConfig;
use esp_radio::wifi::sta::StationConfig;
use esp_radio::wifi::{AuthenticationMethodConfig, Config, Interface, Password, PowerSaveMode, Protocols, Ssid, WifiController};
use reqwless::client::{HttpClient, TlsConfig, TlsVerify};
use reqwless::request::RequestBuilder;
use static_cell::StaticCell;

macro_rules! info {
        ($($arg:tt)*) => {
            ::log::info!("[network] {}", format_args!($($arg)*))
        };
    }

static SETUP_CHANNEL: StaticCell<SetupChannel> = StaticCell::new();
static REQUEST_CHANNEL: StaticCell<RequestChannel> = StaticCell::new();
static RESPONSE_CHANNEL: StaticCell<ResponseChannel> = StaticCell::new();

type SetupChannel = Channel<NoopRawMutex, Result<(), Error>, 1>;
type SetupReceiver = Receiver<'static, NoopRawMutex, Result<(), Error>, 1>;
type SetupSender = Sender<'static, NoopRawMutex, Result<(), Error>, 1>;
type RequestChannel = Channel<NoopRawMutex, Request, 1>;
type RequestReceiver = Receiver<'static, NoopRawMutex, Request, 1>;
type RequestSender = Sender<'static, NoopRawMutex, Request, 1>;
type ResponseChannel = Channel<NoopRawMutex, Result<(), Error>, 1>;
type ResponseReceiver = Receiver<'static, NoopRawMutex, Result<(), Error>, 1>;
type ResponseSender = Sender<'static, NoopRawMutex, Result<(), Error>, 1>;

pub struct Network {
    wifi_config: &'static WifiConfig,
    wifi_peripheral: WIFI<'static>,
}
struct ActiveNetwork {
    _controller: WifiController<'static>,
    stack: Stack<'static>,
}
pub struct NetworkController {
    setup_receiver: SetupReceiver,
    request_sender: RequestSender,
    response_receiver: ResponseReceiver,
}

pub struct Request {
    pub config: HttpConfig,
    pub data: Vec<u8>,
}

impl Network {
    pub fn new(wifi_config: &'static WifiConfig, wifi_peripheral: WIFI<'static>) -> Self {
        Network {
            wifi_config,
            wifi_peripheral,
        }
    }

    pub fn run(self, spawner: Spawner) -> Result<NetworkController, SpawnError> {
        let setup_channel = SETUP_CHANNEL.init(Channel::new());
        let request_channel = REQUEST_CHANNEL.init(Channel::new());
        let response_channel = RESPONSE_CHANNEL.init(Channel::new());

        spawner.spawn(network_task(
            self,
            spawner,
            setup_channel.sender(),
            request_channel.receiver(),
            response_channel.sender(),
        )?);

        Ok(NetworkController {
            setup_receiver: setup_channel.receiver(),
            request_sender: request_channel.sender(),
            response_receiver: response_channel.receiver(),
        })
    }

    async fn setup(self, spawner: Spawner) -> Result<ActiveNetwork, Error> {
        let mut wifi_controller = WifiController::new(self.wifi_peripheral, Default::default())?;
        let station_config = Config::Station(
            StationConfig::default()
                .with_ssid(Ssid::try_from(self.wifi_config.ssid.as_str())?)
                .with_authentication(AuthenticationMethodConfig::WpaWpa2Personal(Password::from(
                    Password::try_from(self.wifi_config.psk.as_str())?,
                ))),
        );
        wifi_controller.set_config(&station_config)?;
        wifi_controller.set_protocols(Protocols::default())?;
        wifi_controller.set_max_tx_power(60)?;
        wifi_controller.set_power_saving(PowerSaveMode::None)?;

        const MAX_RETRY_NUMBER: u32 = 5;
        const RETRY_DELAY: Duration = Duration::from_secs(3);

        let mut scan_retry_number = 0;
        loop {
            if scan_retry_number == MAX_RETRY_NUMBER {
                return Err(Error::SsidNotFoundError());
            }
            info!("scanning SSIDs...");
            let access_points = wifi_controller.scan_async(&ScanConfig::default()).await?;
            if access_points
                .iter()
                .map(|ap|
                         {
                             info!("scanned SSID: {:?}",  ap.ssid.as_str());
                             ap.ssid.as_str()
                         }
                    )
                .any(|ssid| ssid == self.wifi_config.ssid.as_str())
            {
                info!("SSID found");
                break;
            } else {
                scan_retry_number += 1;
                Timer::after(RETRY_DELAY).await;
            }
        }

        let mut connect_retry_number = 0;
        loop {
            info!("connecting to wifi...");
            match wifi_controller.connect_async().await {
                Ok(_) => {
                    info!("connected to wifi");
                    break;
                }
                Err(e) => {
                    info!("connection failed: {}", e);
                    if connect_retry_number == MAX_RETRY_NUMBER {
                        return Err(Error::from(e));
                    } else {
                        connect_retry_number += 1;
                        Timer::after(RETRY_DELAY).await;
                    }
                }
            }
        }
        let config = embassy_net::Config::dhcpv4(Default::default());
        let interface = Interface::station();

        // Init network stack
        // NOTE: DHCP and DNS need one socket slot if enabled. This is why we're
        // provisioning space for 3 sockets here: one for DHCP, one for DNS, and one application code (e.g. TCP).
        static RESOURCES: StaticCell<embassy_net::StackResources<3>> = StaticCell::new();
        let (stack, runner) = embassy_net::new(
            interface,
            config,
            RESOURCES.init(embassy_net::StackResources::new()),
            generate_seed(),
        );
        info!("Starting ip stack");
        // Launch ip stack task that runs `runner.run().await`
        spawner.spawn(ip_stack_task(runner)?);
        // Wait for DHCP config
        stack.wait_config_up().await;
        if let Some(config) = stack.config_v4() {
            info!("Got ip: {}", config.address);
        }
        Ok(ActiveNetwork {
            _controller: wifi_controller,
            stack,
        })
    }
}

impl ActiveNetwork {
    pub async fn post_data(&self, http_config: &HttpConfig, data: Vec<u8>) -> Result<(), Error> {
        info!("posting data...");
        // Allocates buffers for 1 connection with 1024-byte TX and 1024-byte RX buffers (2 KB total)
        let client_state: TcpClientState<1, 1024, 1024> = TcpClientState::new();
        let tcp_client = TcpClient::new(self.stack, &client_state);

        let dns_socket = DnsSocket::new(self.stack);

        let mut tls_read_buf = alloc::vec![0u8; 4096];
        let mut tls_write_buf = alloc::vec![0u8; 4096];

        let tls_config = TlsConfig::new(
            generate_seed(),
            &mut tls_read_buf,
            &mut tls_write_buf,
            TlsVerify::None, // Certificate check is not supported on esp32
        );

        let mut client = HttpClient::new_with_tls(&tcp_client, &dns_socket, tls_config);

        let url = format!(
            "{}:{}{}",
            http_config.domain, http_config.port, http_config.end_point
        );
        info!("url: {}", url);
        let mut request = client
            .request(http_config.method, url.as_str())
            .await?
            .body(data.as_slice());
        info!("request prepared");
        let mut rx_buf = [0u8; 2048];
        let response = request.send(rx_buf.as_mut_slice()).await?;
        info!("response code {}", response.status.0);
        if response.status.is_server_error() {
            return Err(Error::HttpResponseError(response.status.0));
        }

        Ok(())
    }

    pub async fn disconnect(mut self) -> Result<(), Error> {
        info!("disconnecting...");
        self._controller.disconnect_async().await?;
        Ok(())
    }
}

impl NetworkController {
    pub async fn ensure_ready(&self) -> Result<(), Error> {
        self.setup_receiver.receive().await
    }

    pub async fn send_request(&self, request: Request) -> Result<(), Error> {
        self.request_sender.send(request).await;
        self.response_receiver.receive().await
    }
}

#[embassy_executor::task]
async fn network_task(
    network: Network,
    spawner: Spawner,
    setup_sender: SetupSender,
    request_receiver: RequestReceiver,
    response_sender: ResponseSender,
) {
    info!("Network task starting");
    match network.setup(spawner).await {
        Err(e) => {
            info!("Network setup failed: {}", e);
            setup_sender.send(Err(e)).await;
        }
        Ok(active_network) => {
            info!("Network ready");
            setup_sender.send(Ok(())).await;
            let request = request_receiver.receive().await;
            info!("New request to send");
            match active_network
                .post_data(&request.config, request.data)
                .with_timeout(request.config.timeout)
                .await
            {
                Ok(res) => response_sender.send(res).await,
                Err(_) => response_sender.send(Err(Error::HttpTimeoutError())).await,
            }
            _ = active_network.disconnect().await;
        }
    }
}

fn generate_seed() -> u64 {
    let rng = Rng::new();
    (rng.random() as u64) << 32 | rng.random() as u64
}

#[embassy_executor::task]
async fn ip_stack_task(mut runner: Runner<'static, Interface>) {
    runner.run().await
}
