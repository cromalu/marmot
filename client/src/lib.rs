#![no_std]
extern crate alloc;

use crate::config::Config;
use crate::ds18b20::Ds18b20;
use crate::error::Error;
use crate::led::{Led, Status};
use crate::network::{Network, Request};
use crate::peripherals::Peripherals;
use crate::runtime::Runtime;
use alloc::format;
use embassy_time::{Duration, Timer, WithTimeout};
use esp_hal::Async;
use esp_hal::gpio::AnyPin;
use esp_hal::peripherals::WIFI;
use esp_hal::rmt::{Rmt, RxChannelCreator, TxChannelCreator};
use esp_hal::rtc_cntl::sleep::{LowPower, RtcSleepConfig};
use esp_hal::time::Rate;
use log::{error, info};
use static_cell::StaticCell;

mod config;
pub mod ds18b20;
mod error;
mod led;
mod network;
pub mod one_wire;
pub mod peripherals;
pub mod runtime;

/// Client's main logic runs here
pub async fn run(runtime: &Runtime, peripherals: Peripherals) -> ! {
    info!("run - start");

    let rmt = Rmt::new(peripherals.rmt, Rate::from_mhz(80))
        .unwrap()
        .into_async();

    let led = Led::new(rmt.channel0, peripherals.led_gpio).unwrap();
    let led_controller = led.run(runtime.spawner).unwrap();

    led_controller.send(Status::Working).await;

    static CONFIG: StaticCell<Config> = StaticCell::new();
    let config = CONFIG.init(Config::new());

    match try_run(
        runtime,
        rmt.channel1,
        rmt.channel3,
        peripherals.wifi,
        peripherals.ds18b20_gpio,
        config,
    )
    .with_timeout(config.global_timeout)
    .await
    {
        Err(_) => {
            error!("run - global timeout error");
            led_controller.send(Status::Error).await;
        }

        Ok(res) => match res {
            Ok(()) => {
                info!("run - success");
                led_controller.send(Status::Success).await;
            }
            Err(error) => {
                error!("run - error: {:?}", error);
                led_controller.send(Status::Error).await;
            }
        },
    }

    Timer::after(Duration::from_secs(2)).await;
    led_controller.send(Status::Idle).await;
    // tempo so that led can get updated before deep sleep
    Timer::after(Duration::from_millis(200)).await;

    info!("run - going to sleep");
    let mut low_power = LowPower::new(peripherals.low_power);
    let sleep_duration = esp_hal::time::Duration::from_secs(10);
    low_power.set_wakeup_deadline(esp_hal::time::Instant::now() + sleep_duration);
    low_power.sleep_deep(RtcSleepConfig::deep());
}

pub async fn try_run<Tx: TxChannelCreator<'static, Async>, Rx: RxChannelCreator<'static, Async>>(
    runtime: &Runtime,
    ds18b20_tx: Tx,
    ds18b20_rx: Rx,
    wifi_peripheral: WIFI<'static>,
    ds18b20_gpio: AnyPin<'static>,
    config: &'static Config,
) -> Result<(), Error> {
    let network = Network::new(&config.wifi, wifi_peripheral);
    let network_controller = network.run(runtime.spawner)?;

    let ds18b20 = Ds18b20::new(ds18b20_tx, ds18b20_rx, ds18b20_gpio)?;
    let temperature_receiver = ds18b20.run(runtime.spawner)?;

    let temperature = temperature_receiver.receive().await?;
    network_controller.ensure_ready().await?;
    network_controller
        .send_request(Request {
            config: config.http.clone(),
            data: format!("{{temperature:{}}}", temperature).into_bytes(),
        })
        .await?;
    Ok(())
}
