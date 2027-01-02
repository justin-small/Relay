//! Local RTL-SDR over USB (issues 361, 362, 373).
use crate::IqSource;
use rtl_sdr_rs::{DeviceDescriptors, DeviceId, RtlSdr, TunerGain};

pub const RATE: u32 = 2_400_000;

/// The R820T tuner's gain steps (tenths of a dB), as the dongle lists them; a remote `rtl_tcp` server does not say.
pub const R820T_GAINS: [i32; 29] = [
    0, 9, 14, 27, 37, 77, 87, 125, 144, 157, 166, 197, 207, 229, 254, 280, 297, 328, 338, 364, 372, 386, 402, 421, 434, 439, 445,
    480, 496,
];

pub struct Found {
    pub index: usize,
    pub vid: u16,
    pub pid: u16,
    pub manufacturer: String,
    pub product: String,
    pub serial: String,
}

/// Enumerate without opening: safe to poll for hot-plug.
pub fn enumerate() -> Result<Vec<Found>, String> {
    let d = DeviceDescriptors::new().map_err(|e| e.to_string())?;
    Ok(d.iter()
        .enumerate()
        .map(|(index, x)| Found {
            index,
            vid: x.vendor_id,
            pid: x.product_id,
            manufacturer: x.manufacturer.clone(),
            product: x.product.clone(),
            serial: x.serial,
        })
        .collect())
}

pub struct Sdr {
    dev: RtlSdr,
    rate: u32,
}

impl Sdr {
    pub fn open(index: usize) -> Result<Sdr, String> {
        let mut dev = RtlSdr::open(DeviceId::Index(index)).map_err(|e| e.to_string())?;
        dev.set_sample_rate(RATE).map_err(|e| e.to_string())?;
        dev.set_tuner_gain(TunerGain::Auto).map_err(|e| e.to_string())?;
        dev.reset_buffer().map_err(|e| e.to_string())?;
        Ok(Sdr { dev, rate: RATE })
    }
    pub fn gains(&self) -> Result<Vec<i32>, String> {
        self.dev.get_tuner_gains().map_err(|e| e.to_string())
    }
    pub fn set_gain_tenth_db(&mut self, g: i32) -> Result<(), String> {
        self.dev.set_tuner_gain(TunerGain::Manual(g)).map_err(|e| e.to_string())
    }
    pub fn set_auto_gain(&mut self) -> Result<(), String> {
        self.dev.set_tuner_gain(TunerGain::Auto).map_err(|e| e.to_string())
    }
    pub fn set_ppm(&mut self, ppm: i32) -> Result<(), String> {
        self.dev.set_freq_correction(ppm).map_err(|e| e.to_string())
    }
    pub fn set_rate(&mut self, hz: u32) -> Result<(), String> {
        self.dev.set_sample_rate(hz).map_err(|e| e.to_string())?;
        self.rate = hz;
        Ok(())
    }
}

// USB/IP on WSL rejects a one-second IQ transfer (4.8 MB). Keep the caller's
// buffer intact and stop at a short transfer so callers can resume at the right byte.
fn read_usb(buf: &mut [u8], mut transfer: impl FnMut(&mut [u8]) -> Result<usize, String>) -> Result<usize, String> {
    let mut total = 0;
    for chunk in buf.chunks_mut(256 * 1024) {
        let n = transfer(chunk)?;
        total += n;
        if n < chunk.len() {
            break;
        }
    }
    Ok(total)
}

impl IqSource for Sdr {
    fn tune(&mut self, hz: u32) -> Result<(), String> {
        self.dev.set_center_freq(hz).map_err(|e| e.to_string())
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        read_usb(buf, |chunk| self.dev.read_sync(chunk).map_err(|e| e.to_string()))
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
}

#[cfg(test)]
mod tests {
    use super::read_usb;

    #[test]
    fn a_second_of_iq_is_split_without_losing_the_tail() {
        let mut buf = vec![0; 4_800_000];
        let mut sizes = Vec::new();
        let got = read_usb(&mut buf, |chunk| {
            sizes.push(chunk.len());
            chunk.fill(7);
            Ok(chunk.len())
        });
        assert_eq!(got, Ok(buf.len()));
        assert!(buf.iter().all(|&v| v == 7));
        assert_eq!(sizes, [vec![262_144; 18], vec![81_408]].concat());
    }

    #[test]
    fn a_short_transfer_ends_the_read_and_a_device_error_propagates() {
        let mut buf = vec![0; 600_000];
        let mut transfers = [Ok(262_144), Ok(128)].into_iter();
        assert_eq!(read_usb(&mut buf, |_| transfers.next().unwrap_or_else(|| Err("extra transfer".into()))), Ok(262_272));
        assert_eq!(read_usb(&mut buf, |_| Ok(0)), Ok(0));
        assert_eq!(read_usb(&mut buf, |_| Err("gone".into())), Err("gone".into()));
    }
}
