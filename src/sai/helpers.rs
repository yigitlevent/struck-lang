use super::*;

impl Session<'_> {
    pub(crate) fn new<'a>(
        root: PathBuf,
        version: &'static str,
        cache: &'a CheckCache,
        history: &'a History,
        pages: &'a Pages,
    ) -> Session<'a> {
        Session {
            root,
            version,
            cache,
            history,
            pages,
        }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The result kept under `key`, or the one `build` makes, which is kept
    /// in its place.
    pub(crate) fn page_source(
        &self,
        key: String,
        build: impl FnOnce() -> Value,
    ) -> std::sync::Arc<Value> {
        let mut pages = self
            .pages
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((kept, value)) = pages.as_ref() {
            if *kept == key {
                return value.clone();
            }
        }
        let value = std::sync::Arc::new(build());
        *pages = Some((key, value.clone()));
        value
    }

    /// Whether the negotiated schema is `version` or newer.
    pub(crate) fn at_least(&self, version: &str) -> bool {
        let parse = |text: &str| -> Vec<u32> {
            text.split('.')
                .map(|part| part.parse().unwrap_or_default())
                .collect()
        };
        parse(self.version) >= parse(version)
    }

    /// `snapshot` as a result's `meta` gives it: from schema 1.5.0.
    pub(crate) fn meta_snapshot(&self, snapshot: &str) -> Option<String> {
        self.at_least("1.5.0").then(|| snapshot.to_owned())
    }

    /// Loads and checks the project on disk, which must be in the
    /// `expected` state when one is given; returns it with its snapshot.
    pub(crate) fn load(
        &self,
        expected: Option<&str>,
    ) -> Result<(std::sync::Arc<CheckedProject>, String), SaiCallError> {
        let project = self.load_project()?;
        self.check(project, expected)
    }

    /// Checks `project`, which must be in the `expected` state when one is
    /// given, and remembers its diagnostics under its snapshot.
    pub(crate) fn check(
        &self,
        project: crate::project::Project,
        expected: Option<&str>,
    ) -> Result<(std::sync::Arc<CheckedProject>, String), SaiCallError> {
        let (checked, current) = self.check_unrecorded(project, expected)?;
        self.remember(&current, &checked.model.diagnostics);
        Ok((checked, current))
    }

    /// `check`, for a state that may never reach the disk: its diagnostics
    /// are not remembered.
    pub(crate) fn check_unrecorded(
        &self,
        project: crate::project::Project,
        expected: Option<&str>,
    ) -> Result<(std::sync::Arc<CheckedProject>, String), SaiCallError> {
        let current = snapshot(&project);
        expect_snapshot(expected, &current)?;
        Ok((
            self.cache.check(project, crate::verify::check_project),
            current,
        ))
    }

    /// Remembers the diagnostics of the state `current`.
    pub(crate) fn remember(&self, current: &str, diagnostics: &[Diagnostic]) {
        let mut history = self
            .history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        history.retain(|(seen, _)| seen != current);
        if history.len() == HISTORY_LENGTH {
            history.pop_front();
        }
        history.push_back((current.to_owned(), diagnostics.to_vec()));
    }

    /// The snapshot of the project on disk, which must be the `expected` one
    /// when given, for a method that doesn't check the project. Such a method
    /// needs no project: without one, or before schema 1.5.0, it gives no
    /// snapshot, and only an `expected` one makes the failure an error.
    pub(crate) fn current(&self, expected: Option<&str>) -> Result<Option<String>, SaiCallError> {
        if expected.is_none() && !self.at_least("1.5.0") {
            return Ok(None);
        }
        let current = match self.load_project() {
            Ok(project) => snapshot(&project),
            Err(_) if expected.is_none() => return Ok(None),
            Err(error) => return Err(error),
        };
        expect_snapshot(expected, &current)?;
        Ok(self.meta_snapshot(&current))
    }

    /// The paging options of a result computed from `snapshot`.
    pub(crate) fn query(
        &self,
        output_budget: Option<OutputBudgetRequest>,
        continuation: Option<String>,
        snapshot: Option<&str>,
    ) -> QueryOptions {
        QueryOptions {
            output_budget,
            continuation,
            snapshot: snapshot.map(str::to_owned),
            show_snapshot: self.at_least("1.5.0"),
        }
    }

    /// The diagnostics the project had at `snapshot`, if it is remembered.
    pub(crate) fn diagnostics_at(&self, snapshot: &str) -> Option<Vec<Diagnostic>> {
        self.history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .find(|(seen, _)| seen == snapshot)
            .map(|(_, diagnostics)| diagnostics.clone())
    }

    pub(crate) fn load_project(&self) -> Result<crate::project::Project, SaiCallError> {
        if !self.root.is_absolute() {
            return Err(SaiCallError::Operation(SaiError::new(
                "project.invalid_source_path",
                json!({ "path": self.root.to_string_lossy(), "reason": "project_root must be absolute" }),
            )));
        }
        validate_project_root(&self.root).map_err(SaiCallError::Operation)?;
        load_project(&self.root)
            .map_err(project_error)
            .map_err(SaiCallError::Operation)
    }
}

/// `snapshot.mismatch` unless `current` is the `expected` state.
pub(crate) fn expect_snapshot(expected: Option<&str>, current: &str) -> Result<(), SaiCallError> {
    match expected {
        Some(expected) if expected != current => Err(SaiCallError::Operation(SaiError::new(
            "snapshot.mismatch",
            json!({ "expected": expected, "current": current }),
        ))),
        _ => Ok(()),
    }
}

/// Validates a client-supplied project root and returns its canonical form.
pub(crate) fn session_root(root: &str) -> Result<PathBuf, SaiCallError> {
    let root = Path::new(root);
    if !root.is_absolute() {
        return Err(SaiCallError::InvalidParams(
            "project_root must be an absolute path".to_owned(),
        ));
    }
    validate_project_root(root).map_err(SaiCallError::Operation)?;
    Ok(canonical(root))
}

/// The canonical form of an existing root, or the root itself if it can't be
/// resolved (the later load reports that failure).
pub(crate) fn canonical(root: &Path) -> PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
}

pub(crate) fn validate_project_root(root: &Path) -> Result<(), SaiError> {
    let metadata = match fs::metadata(root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(SaiError::not_found(
                "project.not_found",
                "project_root",
                root.to_string_lossy().to_string(),
            ))
        }
        Err(_error) => {
            return Err(SaiError::new(
                "io.failure",
                json!({ "operation": "resolve project root", "path": Value::Null }),
            ))
        }
    };
    if !metadata.is_dir() {
        return Err(SaiError::not_found(
            "project.not_directory",
            "project_root",
            root.to_string_lossy().to_string(),
        ));
    }
    Ok(())
}

pub(crate) fn module_exists(model: &SemanticModel, module: &str) -> bool {
    module == "builtin" || model.modules.iter().any(|info| info.module == module)
}

pub(crate) fn project_error(error: ProjectError) -> SaiError {
    match error {
        ProjectError::Io { operation, .. } => SaiError::new(
            "io.failure",
            json!({ "operation": operation, "path": Value::Null }),
        ),
        ProjectError::NotDirectory(path) => SaiError::not_found(
            "project.not_directory",
            "project_root",
            path.to_string_lossy().to_string(),
        ),
        ProjectError::InvalidSourcePath { path, reason } => SaiError::new(
            "project.invalid_source_path",
            json!({ "path": path, "reason": reason }),
        ),
        ProjectError::SourceTooLarge(path) => {
            SaiError::new("project.source_too_large", json!({ "path": path }))
        }
    }
}

/// Pages `data` to the request's output budget and decodes the page into the
/// method's typed result. The budget counts bytes of the JSON encoding, so
/// paging works on JSON.
pub(crate) fn output_options<T: for<'de> Deserialize<'de>>(
    method: &str,
    original_params: &Value,
    options: &QueryOptions,
    data: Value,
) -> Result<T, SaiCallError> {
    output_page(method, original_params, options, &data)
}

/// `output_options` over a result the caller keeps, such as one shared by
/// the pages of a request.
pub(crate) fn output_page<T: for<'de> Deserialize<'de>>(
    method: &str,
    original_params: &Value,
    options: &QueryOptions,
    data: &Value,
) -> Result<T, SaiCallError> {
    let budget = resolve_budget(options.output_budget.as_ref())?;
    let fingerprint = fingerprint(method, &value_without_options(original_params));
    let array_lengths = top_level_array_lengths(data)?;
    let offsets = match options.continuation.as_deref() {
        Some(token) => {
            let state = decode_continuation(token, method)?;
            if state.method != method || state.fingerprint != fingerprint {
                return Err(SaiCallError::Operation(SaiError::new(
                    "continuation.invalid",
                    json!({ "method": method }),
                )));
            }
            // A page of another project state would not fit this one's;
            // `continuation.stale` says so from schema 1.5.0.
            if let (Some(then), Some(now)) = (&state.snapshot, &options.snapshot) {
                if then != now {
                    if !options.show_snapshot {
                        return Err(invalid_continuation(method));
                    }
                    return Err(SaiCallError::Operation(SaiError::new(
                        "continuation.stale",
                        json!({ "method": method, "snapshot": now }),
                    )));
                }
            }
            if state.offsets.len() != array_lengths.len()
                || array_lengths
                    .keys()
                    .any(|key| !state.offsets.contains_key(key))
                || state.offsets.iter().any(|(key, offset)| {
                    array_lengths.get(key).is_none_or(|length| offset > length)
                })
            {
                return Err(SaiCallError::Operation(SaiError::new(
                    "continuation.invalid",
                    json!({ "method": method }),
                )));
            }
            state.offsets
        }
        None => BTreeMap::new(),
    };

    // A page's size is the result with its arrays emptied, plus the bytes
    // of the items it holds and the commas between them. Each array is
    // encoded from the page's offset only until the budget is full, and
    // only the page chosen is built, so a page costs its own size and not
    // the whole result's: a client that follows every continuation pays
    // for the result once.
    let object = data.as_object().ok_or_else(|| {
        SaiCallError::Internal("SAI operation returned a non-object result".to_owned())
    })?;
    let mut item_bytes: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut skeleton = serde_json::Map::new();
    for (key, value) in object {
        match value.as_array() {
            Some(items) => {
                let offset = offsets.get(key).copied().unwrap_or_default();
                let mut prefix = vec![0];
                for item in items.iter().skip(offset).take(budget.max_items) {
                    let total = prefix.last().copied().unwrap_or_default();
                    if total > budget.max_bytes {
                        break;
                    }
                    let bytes = serde_json::to_vec(item).map_err(internal_error)?.len();
                    prefix.push(total + bytes);
                }
                item_bytes.insert(key.as_str(), prefix);
                skeleton.insert(key.clone(), Value::Array(Vec::new()));
            }
            None => {
                skeleton.insert(key.clone(), value.clone());
            }
        }
    }
    let skeleton = Value::Object(skeleton);
    let page_bytes = |plan: &PagePlan| -> Result<usize, SaiCallError> {
        let mut bytes = 0;
        for (key, (offset, count)) in &plan.taken {
            if *count > 0 {
                // The prefix starts at the page's offset and stops past the
                // budget: a count beyond it makes a page that can't fit.
                let base = offsets.get(key).copied().unwrap_or_default();
                let prefix = &item_bytes[key.as_str()];
                let Some(end) = prefix.get(offset - base + count) else {
                    return Ok(usize::MAX);
                };
                bytes += end - prefix[offset - base] + (count - 1);
            }
        }
        let empty = finish_page(&skeleton, plan, method, fingerprint.as_str(), options)?;
        Ok(bytes + serde_json::to_vec(&empty).map_err(internal_error)?.len())
    };
    let mut low = 0usize;
    let mut high = budget.max_items;
    let mut chosen = None;
    while low <= high {
        let candidate_count = low + (high - low) / 2;
        let plan = plan_page(&array_lengths, &offsets, candidate_count);
        if page_bytes(&plan)? <= budget.max_bytes {
            chosen = Some(plan);
            low = candidate_count + 1;
        } else if candidate_count == 0 {
            break;
        } else {
            high = candidate_count - 1;
        }
    }
    let selected = match chosen {
        Some(plan) => {
            let mut page = skeleton.clone();
            for (key, (offset, count)) in &plan.taken {
                if let (Some(items), Some(all)) = (
                    page.get_mut(key).and_then(Value::as_array_mut),
                    data.get(key).and_then(Value::as_array),
                ) {
                    *items = all[*offset..*offset + *count].to_vec();
                }
            }
            Some(finish_page(
                &page,
                &plan,
                method,
                fingerprint.as_str(),
                options,
            )?)
        }
        None => None,
    };
    let selected = selected.ok_or_else(|| {
        SaiCallError::InvalidParams(
            "output budget is too small to hold the result metadata".to_owned(),
        )
    })?;
    let has_more = selected["meta"]["truncated"] == Value::Bool(true);
    let included_any_items = array_lengths.keys().any(|key| {
        selected
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty())
    });
    if has_more && !included_any_items && budget.max_items > 0 {
        return Err(SaiCallError::InvalidParams(
            "output budget is too small to include the next result item".to_owned(),
        ));
    }
    crate::sai::handlers::decode_result(selected)
}

pub(crate) fn resolve_budget(
    request: Option<&OutputBudgetRequest>,
) -> Result<EffectiveBudget, SaiCallError> {
    let Some(request) = request else {
        return Ok(EffectiveBudget {
            max_bytes: DEFAULT_MAX_BYTES as usize,
            max_items: DEFAULT_MAX_ITEMS as usize,
        });
    };
    if request.max_bytes.is_none() && request.max_items.is_none() {
        return Err(SaiCallError::InvalidParams(
            "output_budget must specify max_bytes, max_items, or both".to_owned(),
        ));
    }
    let max_bytes = request.max_bytes.unwrap_or(DEFAULT_MAX_BYTES);
    let max_items = request.max_items.unwrap_or(DEFAULT_MAX_ITEMS);
    if max_bytes > MAXIMUM_MAX_BYTES || max_items > MAXIMUM_MAX_ITEMS {
        return Err(SaiCallError::InvalidParams(
            "requested output budget exceeds the advertised maximum".to_owned(),
        ));
    }
    Ok(EffectiveBudget {
        max_bytes: max_bytes as usize,
        max_items: max_items as usize,
    })
}

pub(crate) fn top_level_array_lengths(
    data: &Value,
) -> Result<BTreeMap<String, usize>, SaiCallError> {
    let object = data.as_object().ok_or_else(|| {
        SaiCallError::Internal("SAI operation returned a non-object result".to_owned())
    })?;
    Ok(object
        .iter()
        .filter_map(|(key, value)| value.as_array().map(|items| (key.clone(), items.len())))
        .collect())
}

/// Which items of each array a page holds: `(offset, count)` by key.
pub(crate) struct PagePlan {
    taken: BTreeMap<String, (usize, usize)>,
    next_offsets: BTreeMap<String, usize>,
    truncated: bool,
}

/// The page of at most `max_items` items that starts at `offsets`, the
/// arrays filled in priority order.
pub(crate) fn plan_page(
    array_lengths: &BTreeMap<String, usize>,
    offsets: &BTreeMap<String, usize>,
    max_items: usize,
) -> PagePlan {
    let mut taken = BTreeMap::new();
    let mut next_offsets = BTreeMap::new();
    let mut remaining = max_items;
    let mut keys = array_lengths.keys().collect::<Vec<_>>();
    keys.sort_by_key(|key| array_priority(key));
    for key in keys {
        let length = array_lengths[key];
        let offset = offsets.get(key).copied().unwrap_or_default();
        let count = remaining.min(length.saturating_sub(offset));
        taken.insert(key.clone(), (offset, count));
        next_offsets.insert(key.clone(), offset + count);
        remaining -= count;
    }
    let truncated = array_lengths
        .iter()
        .any(|(key, length)| next_offsets.get(key).copied().unwrap_or_default() < *length);
    PagePlan {
        taken,
        next_offsets,
        truncated,
    }
}

/// `page`, whose arrays already hold the plan's items, with its `meta`.
pub(crate) fn finish_page(
    page: &Value,
    plan: &PagePlan,
    method: &str,
    fingerprint: &str,
    options: &QueryOptions,
) -> Result<Value, SaiCallError> {
    let mut result = page.as_object().cloned().ok_or_else(|| {
        SaiCallError::Internal("SAI operation returned a non-object result".to_owned())
    })?;
    let continuation = if plan.truncated {
        Some(encode_continuation(&ContinuationState {
            method: method.to_owned(),
            fingerprint: fingerprint.to_owned(),
            offsets: plan.next_offsets.clone(),
            snapshot: options.snapshot.clone(),
        })?)
    } else {
        None
    };
    let mut meta = json!({ "truncated": plan.truncated, "continuation": continuation });
    if let Some(snapshot) = options.snapshot.as_ref().filter(|_| options.show_snapshot) {
        meta["snapshot"] = json!(snapshot);
    }
    result.insert("meta".to_owned(), meta);
    Ok(Value::Object(result))
}

pub(crate) fn encode_continuation(state: &ContinuationState) -> Result<String, SaiCallError> {
    let bytes = serde_json::to_vec(state).map_err(internal_error)?;
    let mut encoded = String::with_capacity(bytes.len() * 2);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(encoded)
}

pub(crate) fn decode_continuation(
    token: &str,
    method: &str,
) -> Result<ContinuationState, SaiCallError> {
    if token.is_empty() || token.len() > 16_384 || token.len() % 2 != 0 {
        return Err(invalid_continuation(method));
    }
    let mut bytes = Vec::with_capacity(token.len() / 2);
    for pair in token.as_bytes().chunks_exact(2) {
        let digit = |byte: u8| match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        };
        let Some(high) = digit(pair[0]) else {
            return Err(invalid_continuation(method));
        };
        let Some(low) = digit(pair[1]) else {
            return Err(invalid_continuation(method));
        };
        bytes.push((high << 4) | low);
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid_continuation(method))
}

pub(crate) fn array_priority(key: &str) -> u8 {
    match key {
        "diagnostics" => 0,
        "fields" | "methods" | "repairs" => 1,
        "variants" => 2,
        "safety_facts" => 3,
        "extern_items" => 4,
        "checked_files" => 5,
        "fixed" => 6,
        _ => 7,
    }
}

pub(crate) fn invalid_continuation(method: &str) -> SaiCallError {
    SaiCallError::Operation(SaiError::new(
        "continuation.invalid",
        json!({ "method": method }),
    ))
}

pub(crate) fn value_without_options(value: &Value) -> Value {
    let mut value = value.clone();
    if let Some(object) = value.as_object_mut() {
        object.remove("output_budget");
        object.remove("continuation");
        object.remove("expected_snapshot");
    }
    value
}

pub(crate) fn fingerprint(method: &str, params: &Value) -> String {
    hash(format!("{method}:{}", params).as_bytes())
}

/// Names the state of a project: its source paths and texts and the
/// compiler version. Equal snapshots saw the same project.
pub(crate) fn snapshot(project: &crate::project::Project) -> String {
    let mut input = format!("struck {}\n", crate::VERSION).into_bytes();
    if let Some(manifest) = &project.manifest {
        let text = manifest.text();
        input.extend_from_slice(format!("{}\n{}\n", manifest.path(), text.len()).as_bytes());
        input.extend_from_slice(text.as_bytes());
    }
    for module in &project.modules {
        let text = module.source.text();
        input.extend_from_slice(format!("{}\n{}\n", module.source_path, text.len()).as_bytes());
        input.extend_from_slice(text.as_bytes());
    }
    let prelude = [
        (crate::project::PRELUDE_PATH, &project.prelude.schema),
        (crate::project::PRELUDE_CODE_PATH, &project.prelude.code),
    ];
    for (path, text) in prelude {
        if let Some(text) = text {
            input.extend_from_slice(format!("{path}\n{}\n", text.len()).as_bytes());
            input.extend_from_slice(text.as_bytes());
        }
    }
    hash(&input)
}

/// Two FNV-1a variants side by side: stable across runs and platforms.
fn hash(input: &[u8]) -> String {
    let mut first = 0xcbf29ce484222325u64;
    let mut second = 0x84222325cbf29ce4u64;
    for &byte in input {
        first = (first ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        second = (second ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        second ^= second >> 29;
    }
    format!("{first:016x}{second:016x}")
}

pub(crate) fn internal_error(error: serde_json::Error) -> SaiCallError {
    SaiCallError::Internal(error.to_string())
}
