use embassy_executor::SpawnError;
use esp_hal::rmt;
use esp_hal::rmt::ConfigError;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
    #[error("Wifi setup error")]
    WifiSetupError(#[from] esp_radio::wifi::WifiError),
    #[error("Wifi connection error")]
    WifiConnectionError(#[from] esp_radio::wifi::ConnectionError),
    #[error("Ssid not found error")]
    SsidNotFoundError(),
    #[error("Spawn error")]
    SpawnError(#[from] SpawnError),
    #[error("Http request error")]
    HttpRequestError(#[from] reqwless::Error),
    #[error("Http timeout error")]
    HttpTimeoutError(),
    #[error("Http response error")]
    HttpResponseError(u16),
    #[error("Smart led configuration error")]
    SmartLedConfigurationError(#[from] esp_hal_smartled::Error),
    #[error("Rmt config error")]
    RmtConfigError(#[from] ConfigError),
    #[error("Rmt transmission error")]
    RmtTransmissionError(#[from] rmt::Error),
    #[error("Acquisition timeout error")]
    AcquisitionTimeoutError(),
}