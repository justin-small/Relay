//! A WING's meter packet (#1148) of any content: no panic, and either every strip has a level the words can say or nothing is read.
#![no_main]
use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use relay_module_audio_mixers::models::model;
use relay_module_audio_mixers::wing_meters::Meters;

static METERS: LazyLock<Meters> = LazyLock::new(|| Meters::new(model("wing").expect("a model")));

fuzz_target!(|data: &[u8]| {
    let strips = METERS.keys().count();
    // As it came, as Relay's own report, and repeated until it is about as long as a whole one: the fuzzer finds neither the id nor the length itself.
    let long = data.repeat((strips * 16).div_ceil(data.len().max(1)));
    for packet in [data.to_vec(), [b"RLAY".as_slice(), data].concat(), [b"RLAY".as_slice(), &long].concat()] {
        let Some(levels) = METERS.read(&packet) else { continue };
        assert!(packet.len() >= 4 + strips * 16);
        let mut read = 0;
        for (_, db) in levels {
            assert!((-128.0..128.0).contains(&db));
            read += 1;
        }
        assert_eq!(read, strips);
    }
});
