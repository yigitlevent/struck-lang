# Concurrency

[Roadmap](00-index.md)

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-367"></a>367 | Threads that wait in the interpreter | — | The interpreter runs a spawned thread to its end when it is spawned (04 §11.01.07), so a thread that waits for another one (a worker that receives from a channel `main` fills later, the sender of a full channel, a `Condvar` waiter) ends the run, and such a program is checked only natively. Here the interpreter gives each thread a stack of its own and switches between them only where one waits, in an order the program fixes, so a run is the same every time. A conformance fixture whose threads wait for each other then pins its run, and `struck run --interpreted` runs it. | 1–2 weeks | High | Medium | Programs that coordinate threads through channels and condition variables get the interpreter's run pins and interpreted runs, not only a native check. |
| <a id="row-209"></a>209 | Wait on several sources at once | [149](02-standard-library.md#row-149), [#132](https://github.com/yigitlevent/struck-lang/issues/132) | One `wait` call takes a set of sources (sockets, timers, signals, channels) and returns the first one that is ready, built on the poller of row 149 and the signals and timers of issue #132. Struck has no `async` (03 §10.04): a blocking call is a plain call, so code that waits on one thing needs nothing new. | 1 week | High | Medium | A loop reacts to a socket, a timer and a channel, whichever comes first. |
