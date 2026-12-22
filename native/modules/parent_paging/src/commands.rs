//! What Relay's command list (#324) may do with parent pages while the module is on: each is the paging page's own route.

use std::sync::Arc;

use relay_core::commands::{offer as add, Arg, Command, Risk};
use relay_core::Host;

use crate::pager::Pager;

pub(crate) fn offer(host: &Host, pager: &Arc<Pager>) {
    let on = |id: &str, command: Command| add(host, crate::MANIFEST.id, id, command.reads("/api/admin/parent-paging"));
    on("parent_paging.status", Command::get("Parent pages", "The parent pages waiting and showing, with their numbers.", "parent_paging.view", "/api/admin/parent-paging"));
    let post = |label, about, risk, path| Command::post(label, about, "parent_paging.control", risk, path);
    let page = || {
        let pager = Arc::clone(pager);
        Arg::text("page", "The parent page").choices(Box::new(move || pager.pages().into_iter().map(|p| (p.id, p.code)).collect()))
    };
    on("parent_paging.show", post("Show a parent page", "Put a waiting parent page on the screens.", Risk::Confirm, "/api/admin/parent-paging/pages/{page}/show").arg(page()));
    on("parent_paging.clear", post("Clear a parent page", "Take one parent page down.", Risk::Confirm, "/api/admin/parent-paging/pages/{page}/clear").arg(page()));
    on("parent_paging.clear_all", post("Clear every parent page", "Take every parent page down.", Risk::Confirm, "/api/admin/parent-paging/pages/clear"));
}
