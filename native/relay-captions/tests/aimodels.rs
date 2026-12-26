//! The AI models page's reads (`app/aimodels.py`'s `price`, `trim` and `routes`): a picker's prices, its order and each task's route.

use relay_captions::aimodels::{price, routes, trim, trim_openrouter};
use serde_json::{json, Value};

fn shown(pricing: Value) -> (String, Option<bool>) {
    price(Some(&pricing))
}

#[test]
fn a_price_reads_the_way_a_picker_shows_it() {
    assert_eq!(price(None), ("price not listed".to_owned(), None));
    assert_eq!(shown(json!({})), ("price not listed".to_owned(), None));
    assert_eq!(shown(json!({"input": "x"})), ("price not listed".to_owned(), None), "a figure that is not a number is not a price");
    assert_eq!(shown(json!({"input": "0", "output": 0})), ("free".to_owned(), Some(true)));
    assert_eq!(shown(json!({"input": "0.0000001", "output": "0.0000005"})), ("$0.10 in, $0.50 out per 1M tokens".to_owned(), Some(false)), "rounded before it is cut, so 0.0999… reads $0.10");
    assert_eq!(shown(json!({"input": 5e-8, "output": 4e-7})), ("$0.05 in, $0.40 out per 1M tokens".to_owned(), Some(false)));
    assert_eq!(shown(json!({"input": 5e-9, "output": 1e-8})), ("$0.005 in, $0.01 out per 1M tokens".to_owned(), Some(false)));
    assert_eq!(shown(json!({"input": 0.000_003})), ("$3.00 per 1M tokens".to_owned(), Some(false)));
    assert_eq!(shown(json!({"transcription_duration_cost_per_second": 0.0001})), ("$0.36 per hour of audio".to_owned(), Some(false)));
    assert_eq!(shown(json!({"speech_output_cost_per_second": 0.001, "input": 1})), ("$3.60 per hour of audio".to_owned(), Some(false)));
    assert_eq!(shown(json!({"speech_input_character_cost": 0.000_015})), ("$15.00 per 1M characters".to_owned(), Some(false)));
}

#[test]
fn the_list_keeps_what_a_picker_takes_free_first_and_in_a_steady_order() {
    let models = vec![
        json!({"id": "b/paid", "type": "language", "pricing": {"input": 1e-6, "output": 2e-6}}),
        json!({"id": "a/tagged", "type": "language", "tags": ["free"], "pricing": {"input": 1e-6, "output": 2e-6}}),
        json!({"id": "c/free", "name": "Free one", "type": "language", "pricing": {"input": 0, "output": 0}}),
        json!({"id": "s/live-realtime", "type": "transcription"}),
        json!({"id": "t/tts", "type": "speech", "name": ""}),
        json!({"id": "e/embed", "type": "embedding"}),
        json!({"type": "language"}),
        json!("junk"),
    ];
    let got = trim(&models);
    assert_eq!(got.iter().map(|m| m["id"].as_str().unwrap()).collect::<Vec<_>>(), ["a/tagged", "c/free", "b/paid", "t/tts", "s/live-realtime"]);
    assert_eq!((got[0]["price"].clone(), got[0]["free"].clone()), (json!("free"), json!(true)), "a free tag wins over a price");
    assert_eq!(got[1]["name"], "Free one");
    assert_eq!(got[3]["name"], "t/tts", "no name: the id");
    assert_eq!((got[4]["streaming"].clone(), got[4]["price"].clone(), got[4]["free"].clone()), (json!(true), json!("price not listed"), json!(false)));
    let long = json!({"id": "x".repeat(200), "name": "n".repeat(200), "type": "language"});
    let got = trim(&[long]);
    assert_eq!((got[0]["id"].as_str().unwrap().len(), got[0]["name"].as_str().unwrap().len()), (120, 80));
}

#[test]
fn openrouters_list_reads_like_vercels() {
    let model = |id: &str, out: Value, prompt: &str, completion: &str| json!({"id": id, "name": id.to_uppercase(), "architecture": {"output_modalities": out}, "pricing": {"prompt": prompt, "completion": completion}});
    let got = trim_openrouter(&[
        model("a/paid", json!(["text"]), "0.0000001", "0.0000005"),
        model("a/gift:free", json!(["text"]), "0", "0"),
        model("a/router", json!(["text"]), "-1", "-1"),
        model("a/draws", json!(["image", "text"]), "0", "0"),
        model("a/listens", json!(["transcription"]), "0.0001", "0"),
        model("b/voice", json!(["speech"]), "0.000015", "0"),
        model("b/voice-tokens", json!(["speech"]), "0.0000005", "0.00001"),
        json!({"id": "a/bare"}),
        json!("junk"),
    ]);
    let rows: Vec<_> = got.iter().map(|m| (m["id"].as_str().unwrap(), m["type"].as_str().unwrap(), m["price"].as_str().unwrap(), m["free"].as_bool().unwrap())).collect();
    assert_eq!(rows, [
        ("a/gift:free", "language", "free", true),
        ("a/paid", "language", "$0.10 in, $0.50 out per 1M tokens", false),
        ("a/router", "language", "price not listed", false),
        ("b/voice", "speech", "$15.00 per 1M characters", false),
        ("b/voice-tokens", "speech", "$0.50 in, $10.00 out per 1M tokens", false),
    ]);
    assert_eq!(got[0]["name"], "A/GIFT:FREE");
}

#[test]
fn each_task_says_what_it_is_set_to_and_what_it_runs_on() {
    let cfg = json!({"openai_api_key": "sk-o", "ai": {"tasks": {"summaries": {"provider": "openai", "openai_model": "gpt-x"}}}});
    let all = routes(&cfg);
    assert_eq!(all.len(), 4);
    let translation = &all[0];
    assert_eq!((translation["provider"].clone(), translation["running_provider"].clone(), translation["has_key"].clone()), (json!("vercel"), json!("openai"), json!(true)), "Vercel is chosen, only the OpenAI key is saved");
    assert!(translation["warning"].as_str().unwrap().starts_with("Translation is set to the Vercel AI Gateway"));
    assert_eq!((all[2]["running_provider"].clone(), all[2]["running_model"].clone(), all[2]["warning"].clone()), (json!("openai"), json!("gpt-x"), Value::Null));
    assert_eq!((all[3]["kind"].clone(), all[3]["id"].clone()), (json!("speech"), json!("speech")));
    assert!(routes(&json!({}))[0]["has_key"] == json!(false), "no key at all: the chosen provider, with nothing to send");
}
