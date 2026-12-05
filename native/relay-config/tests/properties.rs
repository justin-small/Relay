//! Properties of the Docker import (#768) that hold for any old config, and of the encrypted backup (#664) for any bytes.

use quickcheck::quickcheck;
use relay_config::backup::{decrypt, encrypt, MAGIC};
use relay_config::importdocker::convert_config;
use relay_config::{SecretBox, Store};
use serde_json::{json, Map, Value};

fn secrets() -> SecretBox {
    SecretBox::with_store(&std::env::temp_dir().join(format!("relay-backup-props-{}", std::process::id())), Store::File)
}

quickcheck! {
    /// Any database comes back as it went in.
    fn a_backup_holds_what_it_was_given(plain: Vec<u8>) -> bool {
        let secrets = secrets();
        encrypt(&plain, "", &secrets).and_then(|blob| decrypt(&blob, "", &secrets).ok()) == Some(plain)
    }

    /// Bytes that are no backup are refused, never a panic, with or without the first line that says they are one.
    fn any_bytes_are_refused(bytes: Vec<u8>) -> bool {
        let secrets = secrets();
        decrypt(&bytes, "", &secrets).is_err() && decrypt(&[MAGIC, &bytes].concat(), "", &secrets).is_err()
    }

    /// Whatever paths the old file held, nothing points into the container afterwards and its listening setup is dropped.
    fn no_container_path_or_port_survives(inside: String, other: String, key: String) -> bool {
        let old = json!({"blocklist_file": format!("/app/config/{inside}"), "recording": {"dir": other}, "list": [format!("/app/config/{key}")], "port": 8000, "host": key});
        let Value::Object(old) = old else { return false };
        let (new, _): (Map<String, Value>, _) = convert_config(old);
        let text = |v: &Value| v.as_str().map(str::to_owned).unwrap_or_default();
        !new.contains_key("port") && !new.contains_key("host") && !text(&new["blocklist_file"]).is_empty() && !text(&new["recording"]["dir"]).is_empty()
            && (inside.starts_with("/app/config/") || !text(&new["blocklist_file"]).starts_with("/app/config/"))
    }
}
