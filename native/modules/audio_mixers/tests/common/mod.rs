//! Helpers the show-file tests and the route tests share: archives built in memory, and the two real Avantis exports.
#![allow(dead_code, reason = "a helper that not every test uses")]

pub mod fakes;
pub mod rig;

use std::io::Write;

use flate2::write::GzEncoder;
use flate2::Compression;
use relay_module_audio_mixers::showfile as sf;

pub fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../../../tests/fixtures/ah/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap_or_else(|e| panic!("fixture {name}: {e}"))
}

fn octal(n: usize, width: usize) -> Vec<u8> {
    format!("{n:0w$o}\0", w = width - 1).into_bytes()
}

/// A tar archive (ustar headers) of `files`.
pub fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, data) in files {
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        h[100..108].copy_from_slice(&octal(0o644, 8));
        h[108..116].copy_from_slice(&octal(0, 8));
        h[116..124].copy_from_slice(&octal(0, 8));
        h[124..136].copy_from_slice(&octal(data.len(), 12));
        h[136..148].copy_from_slice(&octal(0, 12));
        h[148..156].copy_from_slice(b"        ");
        h[156] = b'0';
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        let sum: usize = h.iter().map(|b| usize::from(*b)).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&h);
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    out.extend([0u8; 1024]);
    out
}

pub fn gz(data: &[u8]) -> Vec<u8> {
    let mut e = GzEncoder::new(Vec::new(), Compression::fast());
    e.write_all(data).expect("gzip");
    e.finish().expect("gzip")
}

pub fn targz(files: &[(&str, &[u8])]) -> Vec<u8> {
    gz(&tar(files))
}

pub fn sect(label: &str, payload: &[u8]) -> Vec<u8> {
    let mut body = label.as_bytes().to_vec();
    body.push(0);
    body.extend_from_slice(payload);
    let mut out = u16::try_from(body.len()).expect("section size").to_be_bytes().to_vec();
    out.extend(body);
    out
}

pub fn show(version: &str, dat: &[u8]) -> Vec<u8> {
    let scene = "StageBoxScene65535";
    let inner = targz(&[(&format!("{scene}.dat"), dat)]);
    targz(&[("Show/Version.dat", format!("{version}\n").as_bytes()), (&format!("Show/Scenes/{scene}.tar.gz"), &inner)])
}

pub fn name_block(label: &str, names: &[String]) -> Vec<u8> {
    let mut p = vec![1u8];
    for n in names {
        let mut b = n.as_bytes().to_vec();
        b.resize(9, 0);
        p.extend(b);
    }
    p.extend(vec![0u8; names.len()]);
    sect(&format!("{label} Name Colour Manager"), &p)
}

pub fn avantis_dat(records: &[(u8, u16)]) -> Vec<u8> {
    let mut names = vec!["Vox".to_owned()];
    names.extend((2..=96).map(|n| n.to_string()));
    let mut d = vec![0u8; 64];
    d.extend(name_block("Input Channel", &names));
    let mut p = vec![1u8];
    for (t, i) in records {
        p.extend([*t, (*i >> 8) as u8, (*i & 255) as u8]);
    }
    d.extend(sect("Channel Mapper", &p));
    d
}

pub fn none() -> Vec<(u8, u16)> {
    vec![(0x11, 0); sf::AVANTIS_RECORDS]
}

pub fn dlive_dat(active: u8, refs: [(u8, u16); 4]) -> Vec<u8> {
    let mut inputs = Vec::new();
    for n in 0..128 {
        let (a, r) = if n < 3 { (active, refs) } else { (0, [(sf::NONE_DLIVE, 0); 4]) };
        inputs.push(a);
        for (t, i) in r {
            inputs.extend([t, (i >> 8) as u8, (i & 255) as u8]);
        }
    }
    let mut payload = vec![6u8];
    payload.extend(inputs);
    payload.resize(sf::DLIVE_MAPPER_LEN, 0);
    let mut names: Vec<String> = vec!["Pastor".into(), "2".into(), "Keys".into()];
    names.extend((4..=128).map(|n| n.to_string()));
    let mut d = vec![0u8; 64];
    d.extend(name_block("Input Channel", &names));
    d.extend(sect("Channel Mapper", &payload));
    d
}
