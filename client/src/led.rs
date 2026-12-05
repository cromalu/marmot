use crate::error::Error;
use alloc::vec;
use embassy_executor::{SpawnError, Spawner};
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::channel::Sender;
use embassy_sync::channel::{Channel, Receiver};
use embassy_time::{Duration, Timer};
use esp_hal::Async;
use esp_hal::gpio::AnyPin;
use esp_hal::rmt::ChannelCreator;
use esp_hal::time::Rate;
use esp_hal_smartled::{RmtSmartLeds, buffer_size, color_order};

use smart_leds::colors::{BLACK, GREEN, RED, WHITE};
use smart_leds::{RGB8, SmartLedsWriteAsync, brightness};
use static_cell::StaticCell;

macro_rules! info {
        ($($arg:tt)*) => {
            ::log::info!("[led] {}", format_args!($($arg)*))
        };
    }

//type Led<'a> = RmtSmartLeds<'a, { buffer_size::<RGB8>(1) }, Async, RGB8, color_order::Grb>;
type StatusChannel = Channel<NoopRawMutex, Status, 1>;
type StatusSender = Sender<'static, NoopRawMutex, Status, 1>;
type StatusReceiver = Receiver<'static, NoopRawMutex, Status, 1>;

static CHANNEL: StaticCell<StatusChannel> = StaticCell::new();

#[derive(Debug, Clone, Copy)]
pub enum Status {
    Working,
    Success,
    Error,
    Idle,
}

pub struct Led {
    inner: RmtSmartLeds<'static, { buffer_size::<RGB8>(1) }, Async, RGB8, color_order::Grb>,
}

impl Led {
    pub fn new(
        rmt_channel: ChannelCreator<'static, Async, 0>,
        gpio: AnyPin<'static>,
    ) -> Result<Self, Error> {
        let led = RmtSmartLeds::<{ buffer_size::<RGB8>(1) }, _, RGB8, color_order::Grb>::new(
            esp_hal_smartled::WS2812_TIMING,
            rmt_channel,
            gpio,
            Rate::from_mhz(80),
        )?;
        Ok(Self { inner: led })
    }

    pub fn run(self, spawner: Spawner) -> Result<StatusSender, SpawnError> {
        let channel = CHANNEL.init(Channel::new());

        spawner.spawn(led_task(self, channel.receiver())?);
        Ok(channel.sender())
    }

    async fn set_color<'a>(&mut self, color: RGB8) {
        _ = self.inner.write(brightness([color].into_iter(), 10)).await
    }
}

#[embassy_executor::task]
async fn led_task(mut led: Led, receiver: StatusReceiver) {
    info!("Led task starting");
    let mut status = Status::Idle;
    loop {
        info!("New status received: {:?}", status);
        match status {
            Status::Working => {
                let blink_duration = Duration::from_millis(100);
                let blink_colors = vec![WHITE, BLACK];
                for color in blink_colors.iter().cycle() {
                    led.set_color(*color).await;
                    if let Either::Second(new_status) =
                        select(Timer::after(blink_duration), receiver.receive()).await
                    {
                        status = new_status;
                        break;
                    }
                }
            }
            Status::Success => {
                led.set_color(GREEN).await;
                status = receiver.receive().await
            }
            Status::Error => {
                led.set_color(RED).await;
                status = receiver.receive().await
            }
            Status::Idle => {
                led.set_color(BLACK).await;
                status = receiver.receive().await
            }
        }
    }
}
