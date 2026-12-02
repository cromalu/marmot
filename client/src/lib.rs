#![no_std]
extern crate alloc;

use crate::config::Config;
use crate::error::Error;
use crate::led::Status;
use crate::peripherals::Peripherals;
use crate::runtime::Runtime;
use alloc::vec;
use embassy_time::{Duration, Instant, Timer};
use esp_hal::gpio::Level;
use esp_hal::peripherals::WIFI;
use esp_hal::rmt::TxChannelCreator;
use esp_hal::rtc_cntl::sleep::{LowPower, RtcSleepConfig};
use log::{error, info};
use static_cell::StaticCell;
use crate::network::Request;

mod config;
mod error;
mod led;
mod network;
pub mod peripherals;
pub mod runtime;
pub mod sensor;

/// Client's main logic runs here
pub async fn run(runtime: &Runtime, peripherals: Peripherals) -> ! {
    info!("run - start");

    let led_updater = led::start_task(runtime.spawner, peripherals.rmt, peripherals.gpio).unwrap();
    led_updater.send(Status::Working).await;

    static CONFIG: StaticCell<Config> = StaticCell::new();
    let config = CONFIG.init(Config::new());

    match try_run(runtime, peripherals.wifi, config).await {
        Ok(()) => {
            info!("run - success");
            led_updater.send(Status::Success).await;
        }
        Err(error) => {
            error!("run - error: {}", error);
            led_updater.send(Status::Error).await;
        }
    }
    Timer::after(Duration::from_secs(2)).await;

    info!("run - going to sleep");
    let mut low_power = LowPower::new(peripherals.low_power);
    let sleep_duration = esp_hal::time::Duration::from_secs(10);
    low_power.set_wakeup_deadline(esp_hal::time::Instant::now() + sleep_duration);
    low_power.sleep_deep(RtcSleepConfig::deep());
}

pub async fn try_run(
    runtime: &Runtime,
    wifi_peripheral: WIFI<'static>,
    config: &'static Config,
) -> Result<(), Error> {
    let network_controller = network::start_task(runtime.spawner, &config.wifi, wifi_peripheral)?;
    network_controller.ensure_ready().await?;

    // TODO turn on activity led
    // TODO run data acquisition from sensor
    // TODO post data to remote server
    network_controller
        .send_request(Request {
            config: config.http.clone(),
            data: vec![0x31, 0x32, 0x33, 0x34],
        })
        .await?;
    // TODO turn off activity led
    // TODO enforce timeout
    Ok(())
}
