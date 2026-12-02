use crate::error::Error;
use embassy_futures::join::join;
use esp_hal::Async;
use esp_hal::gpio::{
    AnyPin, DriveMode, DriveStrength, Flex, InputConfig, Level, OutputConfig, Pull,
};
use esp_hal::rmt::{
    Channel, ChannelCreator, PulseCode, Rx, RxChannelConfig, RxChannelCreator, Tx, TxChannelConfig,
    TxChannelCreator,
};

macro_rules! info {
        ($($arg:tt)*) => {
            ::log::info!("[one-wire] {}", format_args!($($arg)*))
        };
    }

pub struct OneWire {
    tx: Channel<'static, Async, Tx>,
    rx: Channel<'static, Async, Rx>,
}

impl OneWire {
    pub fn new<Tx: TxChannelCreator<'static, Async>, Rx: RxChannelCreator<'static, Async>>(
        tx_channel_creator: Tx,
        rx_channel_creator: Rx,
        pin: AnyPin<'static>,
    ) -> Result<Self, Error> {
        let mut pin = Flex::new(pin);

        pin.apply_input_config(&InputConfig::default().with_pull(Pull::Up));
        pin.apply_output_config(
            &OutputConfig::default()
                .with_drive_mode(DriveMode::OpenDrain)
                .with_drive_strength(DriveStrength::_40mA),
        );
        pin.set_high();
        pin.set_input_enable(true);
        pin.set_output_enable(true);
        let (input, output) = pin.split();

        let tx = tx_channel_creator
            .configure_tx(
                &TxChannelConfig::default()
                    .with_clk_divider(80)
                    .with_idle_output(true)
                    .with_idle_output_level(Level::High)
                    .with_carrier_modulation(false),
            )?
            .with_pin(output);

        let rx = rx_channel_creator
            .configure_rx(
                &RxChannelConfig::default()
                    .with_clk_divider(80)
                    .with_idle_threshold(1000)
                    .with_filter_threshold(10)
                    .with_carrier_modulation(false),
            )?
            .with_pin(input);

        Ok(Self { tx, rx })
    }

    pub async fn reset(&mut self) -> Result<bool, Error> {
        info!("Reset");

        let tx_pulses = [
            PulseCode::new(Level::Low, 480, Level::High, 480),
            PulseCode::end_marker(),
        ];

        // 2. Buffer to capture the pulses seen on the wire:
        //    - Entry 0: Master's 480 µs Low + 15-60 µs High gap
        //    - Entry 1: Slave's 60-240 µs Low presence pulse + remaining High idle
        let mut rx_buf = [PulseCode::default(); 4];

        // 3. Start RX and TX concurrently so RX doesn't miss the start of the frame
        let (rx_res, tx_res) =
            join(self.rx.receive(&mut rx_buf), self.tx.transmit(&tx_pulses)).await;
        tx_res?;
        rx_res?;

        // 4. Inspect captured pulses for a valid slave presence response (Low for 60..=240 µs)
        let device_present = rx_buf.iter().any(|code| {
            (code.level1() == Level::Low && (50..=260).contains(&code.length1()))
                || (code.level2() == Level::Low && (50..=260).contains(&code.length2()))
        });

        info!("Reset done - device present? {}", device_present);

        Ok(device_present)
    }

    pub async fn write_byte(&mut self, byte: u8) -> Result<(), Error> {
        info!("write byte {:02X}", byte);

        let mut tx_pulses = [PulseCode::end_marker(); 9];

        for i in 0..8 {
            // 1-Wire sends Least Significant Bit (LSB) first
            let bit_is_one = (byte >> i) & 1 == 1;

            tx_pulses[i] = if bit_is_one {
                // Write '1': short 6 µs Low pulse, then 64 µs High
                PulseCode::new(Level::Low, 6, Level::High, 64)
            } else {
                // Write '0': long 60 µs Low pulse, then 10 µs High recovery
                PulseCode::new(Level::Low, 60, Level::High, 10)
            };
        }
        // tx_pulses[8] is already PulseCode::end_marker()
        self.tx.transmit(&tx_pulses).await?;

        info!("write byte done");

        Ok(())
    }

    pub async fn read_byte(&mut self) -> Result<u8, Error> {
        info!("read byte");

        // 1. 8 identical read-initiation slots (6 µs Low + 64 µs High) + end_marker
        let mut tx_pulses = [PulseCode::new(Level::Low, 6, Level::High, 64); 9];
        tx_pulses[8] = PulseCode::end_marker();

        // 2. Buffer for 8 bit pulses + end marker + safety margin
        let mut rx_buf = [PulseCode::default(); 12];

        // 3. Run RX and TX concurrently so RX captures all 8 bit slots in one frame
        let (rx_res, tx_res) =
            join(self.rx.receive(&mut rx_buf), self.tx.transmit(&tx_pulses)).await;
        tx_res?;
        rx_res?;

        // 4. Decode the 8 Low pulses (LSB first)
        let mut byte: u8 = 0;
        let mut bit_index = 0;

        for code in rx_buf.iter() {
            // Check first half of PulseCode
            if code.length1() == 0 {
                break; // End of recorded pulses
            }
            if code.level1() == Level::Low && bit_index < 8 {
                if code.length1() < 15 {
                    byte |= 1 << bit_index; // Short Low (< 15 µs) => '1'
                }
                bit_index += 1;
            }

            // Check second half of PulseCode
            if code.length2() == 0 {
                break;
            }
            if code.level2() == Level::Low && bit_index < 8 {
                if code.length2() < 15 {
                    byte |= 1 << bit_index; // Short Low (< 15 µs) => '1'
                }
                bit_index += 1;
            }
        }
        info!("byte read: {:02X}", byte);
        Ok(byte)
    }

    pub async fn poll(&mut self) -> Result<bool, Error> {
        info!("poll");

        // 1. Single read-initiation slot (6 µs Low + 64 µs High) + end_marker
        let tx_pulses = [
            PulseCode::new(Level::Low, 6, Level::High, 64),
            PulseCode::end_marker(),
        ];

        // 2. Small buffer for 1 pulse + end marker + safety margin
        let mut rx_buf = [PulseCode::default(); 4];

        // 3. Run RX and TX concurrently
        let (rx_res, tx_res) =
            join(self.rx.receive(&mut rx_buf), self.tx.transmit(&tx_pulses)).await;
        tx_res?;
        rx_res?;

        // 4. Default to ready (`true` / bit `1`); return `false` if slave pulled Low (>= 15 µs)
        for code in rx_buf.iter() {
            if code.length1() == 0 {
                break;
            }
            if code.level1() == Level::Low {
                return Ok(code.length1() < 15);
            }

            if code.length2() == 0 {
                break;
            }
            if code.level2() == Level::Low {
                return Ok(code.length2() < 15);
            }
        }
        
        Ok(true)
    }
}
