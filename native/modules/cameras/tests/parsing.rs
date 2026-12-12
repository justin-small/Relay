//! What arrives from a camera, a config file or a person is read without trusting it.

use quickcheck::quickcheck;
use relay_module_cameras::onvif::{elements, profile_tokens, security, utc, xaddrs};
use relay_module_cameras::settings::{clean, camera_url};
use serde_json::json;

#[test]
fn only_plain_rtsp_addresses_are_kept() {
    assert!(camera_url(" rtsp://192.168.1.20:554/stream1 ").is_some());
    for bad in ["", "http://192.168.1.20/", "rtsp://admin:pw@192.168.1.20/", "rtsp://admin@host/", "rtsp://", "file:///etc/passwd"] {
        assert!(camera_url(bad).is_none(), "{bad}");
    }
}

#[test]
fn passwords_go_only_with_cameras_that_exist() {
    let cleaned = clean(&json!({"cameras": [{"id": "a", "url": "rtsp://cam/1"}, {"id": "b", "url": "nope"}], "passwords": {"a": "p", "b": "q", "gone": "r"}}));
    assert_eq!(cleaned["passwords"], json!({"a": "p"}));
    assert_eq!(cleaned["cameras"], json!([{"id": "a", "name": "cam", "url": "rtsp://cam/1", "username": "", "tally": 0,
        "ptz": "", "ptz_address": "", "interlock": "block", "presets": []}]));
}

/// Found by the property above: an address that only grows too long once percent-encoded was kept once and dropped on the next load.
#[test]
fn an_address_too_long_once_encoded_is_refused() {
    let url = format!("rtsp://h/{}", "\u{800}".repeat(150));
    assert_eq!(clean(&json!({"cameras": [{"id": "a", "url": url}]}))["cameras"], json!([]));
}

#[test]
fn share_links_are_kept_only_for_real_cameras_with_whole_tokens() {
    let good = "0123456789abcdef0123456789abcdef";
    let cleaned = clean(&json!({"cameras": [{"id": "a", "url": "rtsp://cam/1"}, {"id": "b", "url": "rtsp://cam/2"}], "shares": {"a": good, "b": "short", "gone": good}, "share_port": 80}));
    assert_eq!((cleaned["shares"].clone(), cleaned["share_port"].clone()), (json!({"a": good}), json!(8096)));
}

#[test]
fn discovery_and_profile_replies_are_read() {
    let reply = r"<e:Envelope><d:XAddrs>http://10.0.0.5/onvif/device_service https://x/ ftp://y</d:XAddrs></e:Envelope>";
    assert_eq!(xaddrs(reply), ["http://10.0.0.5/onvif/device_service"]);
    let profiles = r#"<trt:GetProfilesResponse><trt:Profiles token="main" fixed="true"><tt:Name>x</tt:Name></trt:Profiles><trt:Profiles fixed="true" token="sub&amp;1"/></trt:GetProfilesResponse>"#;
    assert_eq!(profile_tokens(profiles), ["main", "sub&1"]);
    assert_eq!(elements("<tt:Uri>rtsp://10.0.0.5/1</tt:Uri>", "Uri"), ["rtsp://10.0.0.5/1"]);
}

#[test]
fn the_onvif_sign_in_is_a_digest_of_nonce_time_and_password() {
    let header = security("admin", "secret", b"0123456789abcdef", "2026-01-02T03:04:05Z");
    // base64(sha1("0123456789abcdef" + "2026-01-02T03:04:05Z" + "secret")), from `openssl dgst -sha1`.
    assert!(header.contains(">wjpInr7UL0thZOXWecrqoApQnDY=<"), "{header}");
    assert!(!header.contains("secret"));
    assert_eq!(utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(utc(1_767_323_045), "2026-01-02T03:04:05Z");
}

quickcheck! {
    fn any_reply_is_read_without_panicking(xml: String) -> bool {
        xaddrs(&xml).iter().all(|a| a.starts_with("http://")) && profile_tokens(&xml).len() <= xml.len()
    }

    fn cleaning_twice_changes_nothing(name: String, url: String, password: String) -> bool {
        let once = clean(&json!({"cameras": [{"id": "a", "name": name, "url": format!("rtsp://h/{url}")}], "passwords": {"a": password}}));
        clean(&once) == once
    }
}
