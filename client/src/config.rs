use alloc::string::{String, ToString};
use embassy_time::Duration;
use reqwless::request::Method;

pub struct Config {
    pub global_timeout: Duration,
    pub sleep_duration: Duration,
    pub wifi: WifiConfig,
    pub http: HttpConfig,
}
pub struct WifiConfig {
    pub ssid: String,
    pub psk: String,
}

#[derive(Clone)]
pub struct HttpConfig {
    pub domain: String,
    pub end_point: String,
    pub port: u32,
    pub method: Method,
    pub timeout: Duration,
}


impl Config {
    pub fn new() -> Config {
        Config {
            global_timeout: Duration::from_secs(60),
            sleep_duration: Duration::from_secs(10),
            wifi: WifiConfig {
                ssid: String::new(),
                psk: String::new(),
            },
            http: HttpConfig {
                domain: String::new(),
                end_point: String::new(),
                port: 443,
                method: Method::POST,
                timeout: Duration::from_secs(10)
            },

        }
    }
}