//! Stage layouts, props and video inputs (#810): what the control page, a panel's button pages and slide tags all use. Changes go through the same
//! [`Control`], so view-only mode refuses them. A layout, prop or input is named as people read it ([`same_name`]).

use std::sync::Arc;

use relay_core::caps::{page_ref, PanelPages};
use relay_core::text::same_name;
use serde_json::{json, Value};

use crate::client::text;
use crate::control::{seg, Control, ControlError, Done};

/// The most layouts, props or inputs kept from a reply.
const LIST_MAX: usize = 200;

/// `{uuid, name}` of an object that is, or has as `id`, an identifier.
pub fn ident(v: &Value) -> (String, String) {
    let id = if v["id"].is_object() { &v["id"] } else { v };
    (text(id, "uuid"), text(id, "name").trim().to_owned())
}

fn listed(v: &Value) -> Vec<Value> {
    v.as_array()
        .into_iter()
        .flatten()
        .take(LIST_MAX)
        .filter_map(|o| {
            let (uuid, name) = ident(o);
            (!uuid.is_empty()).then(|| json!({"uuid": uuid, "name": name, "active": o["is_active"] == true}))
        })
        .collect()
}

/// `{screens: [{uuid, name, layout}], layouts: [{uuid, name}]}` from the three listings.
pub fn stage_view(screens: &Value, layouts: &Value, map: &Value) -> Value {
    let mut screens = listed(screens);
    for s in &mut screens {
        let shown = map.as_array().into_iter().flatten().find(|m| ident(&m["screen"]).0 == s["uuid"].as_str().unwrap_or(""));
        s["layout"] = json!(shown.map_or_default(|m| ident(&m["layout"]).0));
    }
    json!({"screens": screens, "layouts": listed(layouts)})
}

fn find<'a>(list: &'a Value, name: &str) -> Option<&'a Value> {
    list.as_array()?.iter().find(|o| same_name(o["name"].as_str().unwrap_or(""), name))
}

/// The screens and layout a tag's value means: a layout's name sets every stage screen; `Screen: Layout` sets that one. The whole value is tried
/// as a layout first, so a layout with a colon in its name still works.
pub fn stage_targets(view: &Value, value: &str) -> Result<(Vec<String>, String), String> {
    let uuid = |o: &Value| o["uuid"].as_str().unwrap_or("").to_owned();
    let all = |screens: &Value| screens.as_array().into_iter().flatten().map(uuid).collect::<Vec<_>>();
    if let Some(layout) = find(&view["layouts"], value) {
        let screens = all(&view["screens"]);
        return if screens.is_empty() { Err("ProPresenter has no stage screen.".into()) } else { Ok((screens, uuid(layout))) };
    }
    let Some((screen, layout)) = value.split_once(':') else { return Err(format!("There is no stage layout called \"{value}\".")) };
    let screen = find(&view["screens"], screen.trim()).ok_or_else(|| format!("There is no stage screen called \"{}\".", screen.trim()))?;
    let layout = find(&view["layouts"], layout.trim()).ok_or_else(|| format!("There is no stage layout called \"{}\".", layout.trim()))?;
    Ok((vec![uuid(screen)], uuid(layout)))
}

impl Control {
    pub async fn stage(&self) -> Done<Value> {
        let (screens, layouts, map) = tokio::try_join!(self.get("/v1/stage/screens"), self.get("/v1/stage/layouts"), self.get("/v1/stage/layout_map"))?;
        Ok(stage_view(&screens, &layouts, &map))
    }

    pub async fn set_layout(&self, screen: &str, layout: &str) -> Done {
        self.act(&format!("/v1/stage/screen/{}/layout/{}", seg(screen)?, seg(layout)?)).await?;
        Ok(None)
    }

    pub async fn props(&self) -> Done<Value> {
        Ok(json!({"props": listed(&self.get("/v1/props").await?)}))
    }

    pub async fn prop(&self, prop: &str, op: &str) -> Done {
        if !matches!(op, "trigger" | "clear") {
            return Err(ControlError::Invalid);
        }
        self.act(&format!("/v1/prop/{}/{op}", seg(prop)?)).await?;
        Ok(None)
    }

    pub async fn video_inputs(&self) -> Done<Value> {
        Ok(json!({"inputs": listed(&self.get("/v1/video_inputs").await?)}))
    }

    pub async fn video_input(&self, input: &str) -> Done {
        self.act(&format!("/v1/video_inputs/{}/trigger", seg(input)?)).await?;
        Ok(None)
    }

    // -- by name, as a slide tag says it ----------------------------------------------------------------------------------------------------
    /// A tag's `stage=`, `prop=` or `video-input=` done; the sentence says what happened or what is missing.
    pub async fn by_name(&self, action: &str, value: &str) -> Result<String, String> {
        const AWAY: &str = "ProPresenter did not take that.";
        let gone = |_| AWAY.to_owned();
        match action {
            "stage" => {
                let view = self.stage().await.map_err(gone)?;
                let (screens, layout) = stage_targets(&view, value)?;
                for s in &screens {
                    self.set_layout(s, &layout).await.map_err(gone)?;
                }
                Ok(format!("Stage layout: {value}."))
            }
            "prop" => {
                let all = self.props().await.map_err(gone)?;
                let prop = find(&all["props"], value).ok_or_else(|| format!("There is no prop called \"{value}\"."))?;
                self.prop(prop["uuid"].as_str().unwrap_or(""), "trigger").await.map_err(gone)?;
                Ok(format!("Prop shown: {value}."))
            }
            _ => {
                let all = self.video_inputs().await.map_err(gone)?;
                let input = find(&all["inputs"], value).ok_or_else(|| format!("There is no video input called \"{value}\"."))?;
                self.video_input(input["uuid"].as_str().unwrap_or("")).await.map_err(gone)?;
                Ok(format!("Video input: {value}."))
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------------------------------------ panel pages
const STAGE: &str = "stage-";
const PROPS: &str = "props";
const INPUTS: &str = "inputs";
const CLEAR: &str = "clear";

fn button(id: &str, label: &str, on: Option<bool>) -> Value {
    let mut b = json!({"id": id, "label": label, "colour": ""});
    if let Some(on) = on {
        b["on"] = json!(on);
        b["colour"] = json!("blue");
    }
    b
}

/// The buttons of the page `kind` (the part of its id after the module's), or `None` for no such page.
async fn read_page(c: &Control, kind: &str) -> Option<Vec<Value>> {
    let rows = |v: &Value, key: &str| v[key].as_array().cloned().unwrap_or_default();
    let str_of = |o: &Value, k: &str| o[k].as_str().unwrap_or("").to_owned();
    if let Some(screen) = kind.strip_prefix(STAGE) {
        let view = c.stage().await.ok()?;
        let now = rows(&view, "screens").into_iter().find(|s| s["uuid"] == screen)?;
        return Some(rows(&view, "layouts").iter().map(|l| button(&str_of(l, "uuid"), &str_of(l, "name"), Some(now["layout"] == l["uuid"]))).collect());
    }
    match kind {
        PROPS => Some(rows(&c.props().await.ok()?, "props").iter().map(|p| button(&str_of(p, "uuid"), &str_of(p, "name"), Some(p["active"] == true))).collect()),
        INPUTS => {
            let mut all: Vec<Value> = rows(&c.video_inputs().await.ok()?, "inputs").iter().map(|i| button(&str_of(i, "uuid"), &str_of(i, "name"), None)).collect();
            all.push(button(CLEAR, "Clear video input", None));
            Some(all)
        }
        _ => None,
    }
}

async fn press(c: &Control, module: &str, kind: &str, pressed: &str) -> Result<(), &'static str> {
    // Only a button the page has now: a panel cannot name anything else.
    let buttons = read_page(c, kind).await.ok_or("unreachable")?;
    let found = buttons.iter().find(|b| page_ref(module, b["id"].as_str().unwrap_or("")) == pressed).ok_or("unknown_button")?;
    let id = found["id"].as_str().unwrap_or("");
    let done = if let Some(screen) = kind.strip_prefix(STAGE) {
        c.set_layout(screen, id).await
    } else if kind == PROPS {
        c.prop(id, if found["on"] == true { "clear" } else { "trigger" }).await
    } else if id == CLEAR {
        c.clear("video_input").await
    } else {
        c.video_input(id).await
    };
    match done {
        Ok(_) => Ok(()),
        Err(ControlError::Pro(e)) if e.kind == crate::client::Kind::ViewOnly => Err("refused"),
        Err(_) => Err("unreachable"),
    }
}

/// `(page id, kind, title)`: one page per stage screen, then props and video inputs, each while ProPresenter has any.
fn pages(c: &Control, module: &str) -> Vec<(String, String, String)> {
    let f = c.follower();
    if !f.is_up() {
        return Vec::new();
    }
    let mut kinds: Vec<(String, String)> = listed(&f.data("stage/screens"))
        .iter()
        .map(|s| (format!("{STAGE}{}", s["uuid"].as_str().unwrap_or("")), format!("Stage layout: {}", s["name"].as_str().unwrap_or(""))))
        .collect();
    for (kind, data, title) in [(PROPS, "props", "ProPresenter props"), (INPUTS, "video_inputs", "ProPresenter video inputs")] {
        if !listed(&f.data(data)).is_empty() {
            kinds.push((kind.to_owned(), title.to_owned()));
        }
    }
    kinds.into_iter().map(|(kind, title)| (page_ref(module, &kind), kind, title)).collect()
}

/// The button pages a panel may show.
pub fn panel_pages(module: &'static str, control: &Arc<Control>) -> PanelPages {
    let (list, read, pressed) = (Arc::clone(control), Arc::clone(control), Arc::clone(control));
    let kind_of = move |c: &Control, page: &str| pages(c, module).into_iter().find(|p| p.0 == page).map(|p| p.1);
    PanelPages {
        list: Box::new(move || pages(&list, module).into_iter().map(|(id, _, title)| (id, title)).collect()),
        read: Box::new(move |page| {
            let c = Arc::clone(&read);
            Box::pin(async move {
                let mut buttons = read_page(&c, &kind_of(&c, &page)?).await?;
                for b in &mut buttons {
                    b["id"] = json!(page_ref(module, b["id"].as_str().unwrap_or("")));
                }
                Some(buttons)
            })
        }),
        press: Box::new(move |page, id, _panel| {
            let c = Arc::clone(&pressed);
            Box::pin(async move {
                let kind = kind_of(&c, &page).ok_or("unknown_button")?;
                press(&c, module, &kind, &id).await
            })
        }),
    }
}
