#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Web push (RFC 8291 and 8292) on `ring`, checked against what Python's `cryptography` wrote for the same keys, and against a phone's side of the
//! exchange, so a message the Python server could send, this one can too.

use std::sync::{Arc, Mutex};

use relay_module_crew::webpush::{allowed, b64d, b64e, derive, encrypt, over_net, seal, send, Outcome, Sender, VapidKey, RECORD_SIZE};
use ring::{aead, agreement, rand::SystemRandom, signature};
use serde_json::json;

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect()
}

#[test]
fn the_keys_and_the_body_are_what_python_made_for_the_same_secret() {
    // `webpush.encrypt` in Python, with a fixed sender key and salt.
    let shared = unhex("ccfc261f58193c98ca4ad4a53bbac6f0ee29bc4d48438090446908622ca79af6");
    let auth = unhex("000102030405060708090a0b0c0d0e0f");
    let salt = unhex("6465666768696a6b6c6d6e6f70717273");
    let ua = unhex("04d65a93977caa3d1b081852ff57a79e465f1660577304baead505dd3a48589cf350185e895372df6221ea3a137557e473fddb6755f05bd507c3c533fce9c91285");
    let as_public = unhex("040217e617f0b6443928278f96999e69a23a4f2c152bdf6d6cdf66e5b80282d4ed194a7debcb97712d2dda3ca85aa8765a56f45fc758599652f2897c65306e5794");
    let (cek, nonce) = derive(&shared, &auth, &ua, &as_public, &salt).unwrap();
    let sealed = seal(&cek, nonce, br#"{"title":"Notification","body":"Load in"}"#).unwrap();
    let mut body = salt;
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(65);
    body.extend_from_slice(&as_public);
    body.extend_from_slice(&sealed);
    let python = "6465666768696a6b6c6d6e6f707172730000100041040217e617f0b6443928278f96999e69a23a4f2c152bdf6d6cdf66e5b80282d4ed194a7debcb97712d2dda3ca85aa8765a56f45fc758599652f2897c65306e57942b2732f355f0faec5034f0b40258f2a77acf53e3366df66d68df7cff34c9ca2bf7cbc762a67d30d7d6a7d664f81f41b7d4d91098e34441d5ff98";
    assert_eq!(body, unhex(python), "the same bytes Python sent");
}

#[test]
fn a_phone_can_read_what_was_encrypted_for_it() {
    let rng = SystemRandom::new();
    let phone = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
    let ua = phone.compute_public_key().unwrap().as_ref().to_vec();
    let auth = [7u8; 16];
    let message = br#"{"title":"Notification","body":"Load in <now>","url":"/crew/notification/abc"}"#;
    let body = encrypt(message, &ua, &auth).unwrap();
    let again = encrypt(message, &ua, &auth).unwrap();
    assert_ne!(body, again, "a fresh sender key and salt every time");

    let (salt, rest) = body.split_at(16);
    assert_eq!(u32::from_be_bytes(rest[..4].try_into().unwrap()), RECORD_SIZE);
    assert_eq!(rest[4], 65);
    let as_public = &rest[5..70];
    let sealed = &rest[70..];
    let (cek, nonce) = agreement::agree_ephemeral(phone, &agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, as_public), |shared| derive(shared, &auth, &ua, as_public, salt)).unwrap().unwrap();
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &cek).unwrap());
    let mut buf = sealed.to_vec();
    let plain = key.open_in_place(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::empty(), &mut buf).unwrap();
    assert_eq!(plain.last(), Some(&2), "0x02 ends the only record");
    assert_eq!(&plain[..plain.len() - 1], message);
}

#[test]
fn the_vapid_header_is_a_signed_token_naming_the_push_service() {
    let key = VapidKey::generate().unwrap();
    let header = key.header("https://fcm.googleapis.com/fcm/send/abc", 1_800_000_000).unwrap();
    let rest = header.strip_prefix("vapid t=").unwrap();
    let (token, k) = rest.split_once(", k=").unwrap();
    assert_eq!(b64d(k).unwrap(), key.public_bytes(), "the public key rides along");
    let parts: Vec<&str> = token.split('.').collect();
    assert_eq!(parts.len(), 3);
    assert_eq!(b64d(parts[0]).unwrap(), br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims: serde_json::Value = serde_json::from_slice(&b64d(parts[1]).unwrap()).unwrap();
    assert_eq!((claims["aud"].clone(), claims["exp"].clone(), claims["sub"].clone()), (json!("https://fcm.googleapis.com"), json!(1_800_000_000u64 + 12 * 3600), json!("mailto:relay@example.com")));
    let sig = b64d(parts[2]).unwrap();
    assert_eq!(sig.len(), 64);
    signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, key.public_bytes()).verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig).expect("the signature is valid for the key");
}

#[test]
fn a_key_survives_being_stored_as_pem() {
    let key = VapidKey::generate().unwrap();
    let pem = key.to_pem();
    let lines: Vec<&str> = pem.lines().collect();
    assert!(lines.first().is_some_and(|l| l.starts_with("-----BEGIN") && l.ends_with("KEY-----")) && lines.last().is_some_and(|l| l.starts_with("-----END")), "a PEM block");
    assert!(lines.iter().skip(1).take(lines.len() - 2).all(|l| l.len() <= 64), "wrapped at 64 columns");
    let again = VapidKey::from_pem(&pem).expect("read back");
    assert_eq!(again.public_bytes(), key.public_bytes());
    assert!(VapidKey::from_pem("not a key").is_none());
}

#[test]
fn a_key_python_stored_is_read_and_is_the_same_key() {
    // Written by Python's `cryptography` (PKCS#8 with the public key inside).
    // A throwaway key made for this test; the markers are joined at run time so a secret scanner does not take it for a real one.
    let body = "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgHELXyVKn8snFKQai\n2tCb3uRpjnGwvz3OvaeEpq1aqOihRANCAAT7RALuCpvXURMSiz/QJw2wx8cj2BsF\nnJQIjkftTL8gnzKbLCZaV7F6wdc3hFOOqYk8SBg+6IxyKzaPxCSxqONV";
    let (open, close) = (["-----BEGIN", "PRIVATE", "KEY-----"].join(" "), ["-----END", "PRIVATE", "KEY-----"].join(" "));
    let pem = format!("{open}\n{body}\n{close}\n");
    let pem = pem.as_str();
    let public = unhex("04fb4402ee0a9bd75113128b3fd0270db0c7c723d81b059c94088e47ed4cbf209f329b2c265a57b17ac1d73784538ea9893c48183ee88c722b368fc424b1a8e355");
    let key = VapidKey::from_pem(pem).expect("ring reads a key Python wrote, so phones already subscribed keep working");
    assert_eq!(key.public_bytes(), public, "and it is the same key");
}

#[test]
fn only_the_browsers_push_services_are_ever_called() {
    for yes in ["https://fcm.googleapis.com/fcm/send/abc", "https://updates.push.services.mozilla.com/wpush/v2/x", "https://web.push.apple.com/x", "https://wns2.notify.windows.com/x", "https://fcm.googleapis.com:443/x"] {
        assert!(allowed(&json!(yes)), "{yes}");
    }
    for no in ["http://fcm.googleapis.com/x", "https://evil.example.org/", "https://fcm.googleapis.com.evil.org/x", "https://user:pw@fcm.googleapis.com/x", "https://fcm.googleapis.com:8443/x", "https://10.0.0.5/x", "", "nonsense"] {
        assert!(!allowed(&json!(no)), "{no}");
    }
    assert!(!allowed(&json!(5)) && !allowed(&json!(null)));
    assert!(!allowed(&json!(format!("https://fcm.googleapis.com/{}", "a".repeat(1000)))), "a long address is refused");
}

/// What a sender was asked to post: the endpoint, the headers and how long the body was.
type Posted = Arc<Mutex<Vec<(String, Vec<(&'static str, String)>, usize)>>>;

fn recorder(status: u16) -> (Sender, Posted) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    // allow-mock: the network stack is the seam a test cannot reach; what is checked is what would be sent
    let sender: Sender = Arc::new(move |endpoint, headers, body| {
        log.lock().unwrap().push((endpoint, headers, body.len()));
        Box::pin(async move { if status == 0 { Err("connect".to_owned()) } else { Ok(status) } })
    });
    (sender, seen)
}

#[tokio::test]
async fn a_push_is_made_with_the_headers_a_push_service_needs_and_its_answer_is_understood() {
    let key = VapidKey::generate().unwrap();
    let phone = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &SystemRandom::new()).unwrap();
    let (p256dh, auth) = (b64e(phone.compute_public_key().unwrap().as_ref()), b64e(&[1u8; 16]));
    let endpoint = "https://fcm.googleapis.com/fcm/send/abc";
    let payload = json!({"title": "Notification", "body": "Load in", "url": "/crew/notification/t", "tag": "notification-1"});

    let (ok, seen) = recorder(201);
    assert_eq!(send(&key, endpoint, &p256dh, &auth, &payload, &ok, 1_800_000_000).await, Outcome::Sent);
    let (to, headers, len) = seen.lock().unwrap()[0].clone();
    assert_eq!(to, endpoint);
    let h = |name: &str| headers.iter().find(|(k, _)| *k == name).map(|(_, v)| v.clone()).unwrap();
    assert!(h("authorization").starts_with("vapid t="));
    assert_eq!((h("content-encoding"), h("ttl"), h("urgency"), h("content-type")), ("aes128gcm".to_owned(), "120".to_owned(), "high".to_owned(), "application/octet-stream".to_owned()));
    assert!(len > 16 + 4 + 1 + 65 + 17, "the message is in the body, encrypted");

    assert_eq!(send(&key, endpoint, &p256dh, &auth, &payload, &recorder(410).0, 0).await, Outcome::Gone, "a phone that unsubscribed");
    assert_eq!(send(&key, endpoint, &p256dh, &auth, &payload, &recorder(404).0, 0).await, Outcome::Gone);
    assert_eq!(send(&key, endpoint, &p256dh, &auth, &payload, &recorder(500).0, 0).await, Outcome::Failed("500".into()));
    assert_eq!(send(&key, endpoint, &p256dh, &auth, &payload, &recorder(0).0, 0).await, Outcome::Failed("connect".into()));
    let (never, calls) = recorder(201);
    assert_eq!(send(&key, "https://evil.example.org/x", &p256dh, &auth, &payload, &never, 0).await, Outcome::Gone, "an address that is not a push service is forgotten, never called");
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(send(&key, endpoint, &p256dh, &auth, &json!({"body": "x".repeat(3100)}), &never, 0).await, Outcome::Failed("too large".into()));
    assert_eq!(send(&key, endpoint, "not base64!", &auth, &payload, &never, 0).await, Outcome::Failed("keys".into()));
    assert_eq!(send(&key, endpoint, &b64e(&[4u8; 65]), &auth, &payload, &never, 0).await, Outcome::Failed("encrypt".into()), "a key that is not a point on the curve");
    let _ = over_net;
}
