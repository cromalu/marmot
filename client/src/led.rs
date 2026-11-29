use crate::error::LedError;
use alloc::vec;
use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::channel::Sender;
use embassy_sync::channel::{Channel, Receiver};
use embassy_time::{Duration, Timer};
use esp_hal::Async;
use esp_hal::gpio::AnyPin;
use esp_hal::peripherals::RMT;
use esp_hal::rmt::Rmt;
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

type Led<'a> = RmtSmartLeds<'a, { buffer_size::<RGB8>(1) }, Async, RGB8, color_order::Grb>;
type StatusChannel = Channel<NoopRawMutex, Status, 1>;
type StatusSender = Sender<'static, NoopRawMutex, Status, 1>;
type StatusReceiver = Receiver<'static, NoopRawMutex, Status, 1>;

async fn set_color<'a>(led: &mut Led<'a>, color: RGB8) {
    _ = led.write(brightness([color].into_iter(), 10)).await
}

#[derive(Debug, Clone, Copy)]
pub enum Status {
    Working,
    Success,
    Error,
    Idle,
}

pub fn start_task(
    spawner: Spawner,
    rmt: RMT<'static>,
    gpio: AnyPin<'static>,
) -> Result<StatusSender, LedError> {
    let rmt = Rmt::new(rmt, Rate::from_mhz(80))?.into_async();
    let led = RmtSmartLeds::<{ buffer_size::<RGB8>(1) }, _, RGB8, color_order::Grb>::new(
        esp_hal_smartled::WS2812_TIMING,
        rmt.channel0,
        gpio,
        Rate::from_mhz(80),
    )
    .map_err(|_| LedError::SmartLedError())?;

    static CHANNEL: StaticCell<StatusChannel> = StaticCell::new();
    let channel = CHANNEL.init(Channel::new());

    spawner.spawn(led_task(led, channel.receiver())?);
    Ok(channel.sender())
}

#[embassy_executor::task]
async fn led_task(mut led: Led<'static>, receiver: StatusReceiver) {
    info!("Led task starting");
    let mut status = Status::Idle;
    loop {
        info!("New status received: {:?}", status);
        match status {
            Status::Working => {
                let blink_duration = Duration::from_millis(100);
                let blink_colors = vec![WHITE, BLACK];
                for color in blink_colors.iter().cycle() {
                    set_color(&mut led, *color).await;
                    if let Either::Second(new_status) =
                        select(Timer::after(blink_duration), receiver.receive()).await
                    {
                        status = new_status;
                        break;
                    }
                }
            }
            Status::Success => {
                set_color(&mut led, GREEN).await;
                status = receiver.receive().await
            }
            Status::Error => {
                set_color(&mut led, RED).await;
                status = receiver.receive().await
            }
            Status::Idle => {
                set_color(&mut led, BLACK).await;
                status = receiver.receive().await
            }
        }
    }
}
