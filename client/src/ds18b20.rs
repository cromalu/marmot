use crate::error::Error;
use crate::one_wire::OneWire;
use embassy_executor::{SpawnError, Spawner};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::channel::{Channel, Receiver, Sender};
use embassy_time::{Duration, Instant, Timer};
use esp_hal::Async;
use esp_hal::gpio::AnyPin;
use esp_hal::rmt::{RxChannelCreator, TxChannelCreator};
use fixed::types::I12F4;
use static_cell::StaticCell;

macro_rules! info {
        ($($arg:tt)*) => {
            ::log::info!("[ds18b20] {}", format_args!($($arg)*))
        };
    }
type TemperatureChannel = Channel<NoopRawMutex, Result<I12F4, Error>, 1>;
type TemperatureReceiver = Receiver<'static, NoopRawMutex, Result<I12F4, Error>, 1>;
type TemperatureSender = Sender<'static, NoopRawMutex, Result<I12F4, Error>, 1>;

static TEMPERATURE_CHANNEL: StaticCell<TemperatureChannel> = StaticCell::new();

pub struct Ds18b20 {
    one_wire: OneWire,
}

impl Ds18b20 {
    pub fn new<Tx: TxChannelCreator<'static, Async>, Rx: RxChannelCreator<'static, Async>>(
        tx_channel_creator: Tx,
        rx_channel_creator: Rx,
        pin: AnyPin<'static>,
    ) -> Result<Self, Error> {
        let one_wire = OneWire::new(tx_channel_creator, rx_channel_creator, pin)?;
        Ok(Self { one_wire })
    }

    pub fn run(self, spawner: Spawner) -> Result<TemperatureReceiver, SpawnError> {
        let temperature_channel = TEMPERATURE_CHANNEL.init(Channel::new());
        spawner.spawn(temperature_task(self, temperature_channel.sender())?);
        Ok(temperature_channel.receiver())
    }

    async fn read_temperature(&mut self) -> Result<I12F4, Error> {
        info!("Launching temperature acquisition");

        // one wire protocol sequence should be:

        // 1. issue reset pulse
        self.one_wire.reset().await?;

        // 2. issue 'skip rom' command (CC) (considering there is a single sensor on the bus)
        self.one_wire.write_byte(0xCC).await?;

        // 3. issue 'convert temperature' command (44)
        self.one_wire.write_byte(0x44).await?;

        // 4. read time slot until response is one / or wait for 750 ms for max resolution
        let deadline = Instant::now() + Duration::from_millis(800);
        loop {
            if self.one_wire.poll().await? {
                break;
            }

            if Instant::now() >= deadline {
                // Handle timeout / disconnected sensor
                info!("Temperature read time expired");
                return Err(Error::AcquisitionTimeoutError());
            }

            Timer::after(Duration::from_millis(10)).await;
        }

        info!("Reading temperature");

        // 6. issue reset pulse
        self.one_wire.reset().await?;

        // 7. issue 'skip rom' command (CC) (considering there is a single sensor on the bus)
        self.one_wire.write_byte(0xCC).await?;

        // 8. issue  'read scratch pad' command (BE)
        //      9 bytes to be read (temperature written on byte 0 and byte 1)
        //      The data transfer starts with the least significant bit of byte 0 and continues through the scratchpad until the 9th byte (byte 8 – CRC) is read
        self.one_wire.write_byte(0xBE).await?;
        let mut scratchpad = [0u8; 9];
        for byte in &mut scratchpad {
            *byte = self.one_wire.read_byte().await?
        }
        let temperature = I12F4::from_le_bytes([scratchpad[0], scratchpad[1]]);
        //TODO check crc

        // 9. issue reset pulse
        self.one_wire.reset().await?;
        info!("Temperature read: {:?}°C ", temperature);

        Ok(temperature)
    }
}
#[embassy_executor::task]
pub async fn temperature_task(mut ds18b20: Ds18b20, temperature_sender: TemperatureSender) {
    temperature_sender
        .send(ds18b20.read_temperature().await)
        .await
}
