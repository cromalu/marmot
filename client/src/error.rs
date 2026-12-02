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
    #[error("Spawn error")]
    SpawnError(#[from] SpawnError),
    #[error("Http request error")]
    HttpRequestError(#[from] reqwless::Error),
    #[error("Http response error")]
    HttpResponseError(u16),
    #[error("Rmt config error")]
    RmtConfigError(#[from] ConfigError),
    #[error("Rmt transmission error")]
    RmtTransmissionError(#[from] rmt::Error),
    #[error("Acquisition timeout error")]
    AcquisitionTimeoutError(),
}


#[derive(Error, Debug)]
pub enum SensorError {
    #[error("Rmt config error")]
    RmtConfigError(#[from] ConfigError),
    //#[error("One wire error")]
    //OneWireError(#[from] esp_hal_rmt_onewire::Error),

}

#[derive(Error, Debug)]
pub enum LedError {
    #[error("Rmt config error")]
    RmtConfigError(#[from] ConfigError),
    #[error("Smart led error")]
    SmartLedError(),
    #[error("Spawn error")]
    SpawnError(#[from] SpawnError),
}
