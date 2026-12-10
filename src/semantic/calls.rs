//! Method-call facts for `symbol.inspect`: what
//! each method call resolved to.

use super::*;
use crate::typecheck::MethodVia;

/// One method call inside an inspected symbol.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MethodCallInfo {
    /// The callee, `receiver.name`.
    pub range: SourceRange,
    pub name: String,
    pub via: MethodViaInfo,
    /// The trait as written, `Show` or `Sequence<Item = i32>`; `None` for
    /// an inherent method.
    pub r#trait: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MethodViaInfo {
    Inherent,
    Impl,
    Bound,
    Dyn,
}

/// One allocation site inside an inspected symbol.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AllocationInfo {
    /// The callee, `Box.new`.
    pub range: SourceRange,
    pub allocator: AllocatorInfo,
    /// `Box.tryNew`/`tryNewIn`: gives the value back instead of aborting.
    pub fallible: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AllocatorInfo {
    Global,
    Arena,
    /// Not known because of errors.
    Unknown,
}

/// The allocation sites inside `within`, in source order.
pub fn allocation_facts(types: &TypeCheckOutput, within: &SourceRange) -> Vec<AllocationInfo> {
    let mut sites: Vec<AllocationInfo> = types
        .allocations
        .values()
        .filter(|site| {
            site.range.path == within.path
                && within.start_byte <= site.range.start_byte
                && site.range.end_byte <= within.end_byte
        })
        .map(|site| AllocationInfo {
            range: site.range.clone(),
            allocator: match &site.allocator {
                crate::typecheck::Type::Named(key, _) if key.name == "Global" => {
                    AllocatorInfo::Global
                }
                crate::typecheck::Type::Named(key, _) if key.name == "Arena" => {
                    AllocatorInfo::Arena
                }
                _ => AllocatorInfo::Unknown,
            },
            fallible: site.fallible,
        })
        .collect();
    sites.sort_by_key(|site| (site.range.start_byte, site.range.end_byte));
    sites
}

/// A `parallel for` the iteration rule accepted (schema 1.14.0, 03 §10.02).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ParallelLoopInfo {
    pub range: SourceRange,
    pub places: Vec<ParallelPlaceInfo>,
}

/// A place a `parallel for` reaches, and the rule that allows it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ParallelPlaceInfo {
    /// `out`, `bodies.position`, or the bound element's name.
    pub place: String,
    /// `element_of_iteration`, `written_at_index` or
    /// `read_by_every_iteration`.
    pub rule: String,
}

/// The accepted `parallel for` loops inside `within`, in source order.
pub fn parallel_loop_facts(
    loops: &[crate::ownership::ParallelLoop],
    within: &SourceRange,
) -> Vec<ParallelLoopInfo> {
    let mut found: Vec<ParallelLoopInfo> = loops
        .iter()
        .filter(|found| {
            found.range.path == within.path
                && within.start_byte <= found.range.start_byte
                && found.range.end_byte <= within.end_byte
        })
        .map(|found| ParallelLoopInfo {
            range: found.range.clone(),
            places: found
                .places
                .iter()
                .map(|(place, rule)| ParallelPlaceInfo {
                    place: place.clone(),
                    rule: (*rule).to_owned(),
                })
                .collect(),
        })
        .collect();
    found.sort_by_key(|found| found.range.start_byte);
    found
}

/// A call that starts a thread or takes a lock (schema 1.13.0, 03 §10.01).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadSiteInfo {
    pub range: SourceRange,
    /// `Thread.spawn`, `Scope.spawn`, `Mutex.lock`, …
    pub operation: String,
}

/// The calls of kind `site` inside `within`, in source order.
pub fn thread_site_facts(
    sites: &[crate::effects::ThreadSiteCall],
    within: &SourceRange,
    site: crate::project::ThreadSite,
) -> Vec<ThreadSiteInfo> {
    sites
        .iter()
        .filter(|call| {
            call.site == site
                && call.range.path == within.path
                && within.start_byte <= call.range.start_byte
                && call.range.end_byte <= within.end_byte
        })
        .map(|call| ThreadSiteInfo {
            range: call.range.clone(),
            operation: call.operation.clone(),
        })
        .collect()
}

/// The method calls whose callee lies inside `within`, in source order.
pub fn method_call_facts(types: &TypeCheckOutput, within: &SourceRange) -> Vec<MethodCallInfo> {
    let mut calls: Vec<MethodCallInfo> = types
        .method_calls
        .values()
        .filter(|call| {
            call.range.path == within.path
                && within.start_byte <= call.range.start_byte
                && call.range.end_byte <= within.end_byte
        })
        .map(|call| MethodCallInfo {
            range: call.range.clone(),
            name: call.name.clone(),
            via: match call.via {
                MethodVia::Inherent => MethodViaInfo::Inherent,
                MethodVia::Impl => MethodViaInfo::Impl,
                MethodVia::Bound => MethodViaInfo::Bound,
                MethodVia::Dynamic => MethodViaInfo::Dyn,
            },
            r#trait: call.trait_name.clone(),
        })
        .collect();
    calls.sort_by_key(|call| (call.range.start_byte, call.range.end_byte));
    calls
}

/// One transformation chain inside an inspected symbol.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PipelineInfo {
    /// The chain through its consumer; for a bound intermediate, its
    /// initializer.
    pub range: SourceRange,
    /// The steps, first to last: `Slice.map`.
    pub steps: Vec<String>,
    /// `Vec.sum`, or `for` for a loop over the chain.
    pub consumer: String,
    /// Runs as one pass with no intermediate collection (03 §09.04).
    pub fused: bool,
    /// The condition that failed when it isn't fused.
    pub reason: Option<String>,
}

/// The transformation chains inside `within`, in source order.
pub fn pipeline_facts(
    pipelines: &[crate::effects::Pipeline],
    within: &SourceRange,
) -> Vec<PipelineInfo> {
    pipelines
        .iter()
        .filter(|pipeline| {
            pipeline.range.path == within.path
                && within.start_byte <= pipeline.range.start_byte
                && pipeline.range.end_byte <= within.end_byte
        })
        .map(|pipeline| PipelineInfo {
            range: pipeline.range.clone(),
            steps: pipeline.steps.clone(),
            consumer: pipeline.consumer.clone(),
            fused: pipeline.fused,
            reason: pipeline.reason.clone(),
        })
        .collect()
}
