//! The calls of each function that start a thread or take a lock, for
//! `symbol.inspect` (03 §10.01).

use super::calls::{classify_callee, collect_block_calls, Callee};
use super::*;
use crate::project::ThreadSite;

/// One call that starts a thread or takes a lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadSiteCall {
    pub range: SourceRange,
    /// The operation's key name, `Thread.spawn` or `Mutex.lock`.
    pub operation: String,
    pub site: ThreadSite,
}

/// Every such call in the project's own bodies, lambdas included, in
/// source order.
pub(super) fn thread_sites(context: &Context, nested: &BTreeSet<NodeKey>) -> Vec<ThreadSiteCall> {
    let prelude = [crate::project::PRELUDE_MODULE.to_owned()];
    let mut sites = Vec::new();
    for module in &context.project.modules {
        if module.module_path == prelude {
            continue;
        }
        for member in members(context, module) {
            let Some(body) = &member.function.body else {
                continue;
            };
            let mut calls = Vec::new();
            collect_block_calls(body, &mut calls);
            for call in calls {
                let Callee::Known(key) = classify_callee(context, module.id, &call, nested) else {
                    continue;
                };
                if key.module != prelude {
                    continue;
                }
                let Some(known) = key
                    .split_member()
                    .and_then(|(owner, name)| crate::project::known(owner, name))
                else {
                    continue;
                };
                if known.site == ThreadSite::None {
                    continue;
                }
                sites.push(ThreadSiteCall {
                    range: module.source.range(call.span()),
                    operation: key.name.clone(),
                    site: known.site,
                });
            }
        }
    }
    sites.sort_by(|a, b| {
        (&a.range.path, a.range.start_byte, a.range.end_byte).cmp(&(
            &b.range.path,
            b.range.start_byte,
            b.range.end_byte,
        ))
    });
    sites.dedup();
    sites
}
