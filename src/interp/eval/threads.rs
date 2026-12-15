//! Threads in the interpreter (03 §10.01). The interpreter runs a spawned
//! thread to its end when it starts, in the spawner's place, and keeps its
//! result for `join`: a run is the same every time, and a thread that
//! aborts aborts the program there. A thread that would wait for its
//! spawner to act later can't run this way. It takes a thread's stack
//! size and keeps its own depth limit, and counts one core.

use super::transform::usize_value;
use super::*;
use crate::project::ThreadOp;

impl<'a> Interpreter<'a> {
    /// `RawThread.name(values)`.
    pub(super) fn raw_thread(
        &mut self,
        op: ThreadOp,
        values: Vec<Value<'a>>,
        range: SourceRange,
    ) -> Eval<'a, Value<'a>> {
        let mut values = values.into_iter();
        let mut next = || {
            values.next().map_or_else(
                || fault("a `RawThread` operation is missing an argument"),
                Ok,
            )
        };
        if op == ThreadOp::Cores {
            return Ok(usize_value(1));
        }
        if op == ThreadOp::New {
            if self.budget_full() {
                let range = self.caller.clone().unwrap_or(range);
                return Err(Flow::Abort(Abort::OutOfMemory { range }));
            }
            self.live += 1;
            self.thread_results.push(None);
            return Ok(usize_value(self.thread_results.len() - 1));
        }
        let handle = match next()? {
            reference @ Value::Ref(_) => peek(&self.target(&reference)?)?,
            other => other,
        };
        let Value::Int(id, _) = handle else {
            return fault(format!("`{handle}` is not a thread"));
        };
        let Ok(id) = usize::try_from(id) else {
            return fault(format!("thread id {id}"));
        };
        match op {
            ThreadOp::Start => {
                let job = next()?;
                let Some((_, (module, function))) = self.index.functions.iter().find(|(key, _)| {
                    key.name == "threadEntry" && key.module == [crate::project::PRELUDE_MODULE]
                }) else {
                    return fault("the prelude has no `threadEntry`");
                };
                let (module, function) = (*module, *function);
                let caller = self.caller.take();
                let ran = self.call_function(module, function, vec![job]);
                self.caller = caller;
                match ran {
                    Ok(_) | Err(Flow::Return(_)) => Ok(Value::Unit),
                    Err(flow) => Err(flow),
                }
            }
            ThreadOp::Put => {
                self.thread_results[id] = Some(next()?);
                Ok(Value::Unit)
            }
            ThreadOp::Join => {
                self.live -= 1;
                self.thread_results[id]
                    .take()
                    .map_or_else(|| fault("a thread ended without its result"), Ok)
            }
            ThreadOp::New | ThreadOp::Cores => fault("a `RawThread` operation run twice"),
        }
    }
}
