# Standard library

[Roadmap](00-index.md)

## Numbers and math

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-215"></a>215 | The Euclidean remainder | — | A function of `Math` whose result is never negative for a positive divisor: for `-1` and `5` it gives `4`, where `%` gives `-1`. For integers and floats. | Half a day | Low | Low | Wrapping an angle or a grid coordinate needs it, and each project writes it by hand. |
| <a id="row-218"></a>218 | Root and minimum of a function of one number | — | Functions of `Math` that take a closure and an interval: a root by bisection and by Newton's method, and a minimum by golden-section search. | 2–3 days | Low | Low | Orbits and intercepts need them, and each is a loop that is easy to get wrong. |
| <a id="row-170"></a>170 | Statistics and complex numbers | — | `Math.mean`, `median`, `variance`, `standardDeviation` and `percentile` on a `Slice<T: Float>`, with floats added in the balanced-tree order of 03 §09.04; `Complex<T: Float>` with the operator traits (`Float` gives a `T` no operator, 01 §05.04.02, so the row states the bounds that do), `abs`, `arg`, `conj`, `exp` and `sqrt`. | 3–4 days | Low | Low | Numeric programs start from these. |
| <a id="row-169"></a>169 | `BigInt` and `Decimal` | — | `BigInt`: an integer of any size with the operator traits, `Ord`, `Show`, parsing ([02 §07.06.15](../design/02-memory/07.06-standard-collection-api/07.06.15-text-operations.md)) and conversions that fail when a value doesn't fit. `Decimal`: a base-ten number with a stated scale for money, exact addition and multiplication, and a rounding mode stated at each division or rescale. The row settles `Decimal`'s size (128 bits, or a `BigInt` with a scale). | 1–2 weeks | High | Medium | `f64` gives wrong cents, and an `i64` overflows on a factorial. |

## Vectors and geometry

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-141"></a>141 | Matrices | — | `Matrix2`, `Matrix3` and `Matrix4`: identity, multiplication with a matrix and with a vector, transpose, determinant, inverse (an `Option`), and the 4×4 builders (translation, rotation, scale, perspective, look-at). Column major, each column a vector. No general `Matrix<T, R, C>`: a program that needs one writes it with constant parameters (row 238). | 3–4 days | Medium | Medium | Transforms in graphics and small linear systems. |
| <a id="row-171"></a>171 | Quaternions and geometry | [141](#row-141) | `Quaternion<T>`: from an axis and an angle, from and to a rotation matrix (row 141), multiplication, rotating a vector, `slerp`. Shapes over `Vector2D` and `Vector3D`: `Rect`, `Box3D` (axis-aligned), `Circle`, `Sphere`, `Ray`, `Plane`, with contains, intersects, a ray's hit distance, and union. | 1 week | Medium | Medium | Rotations in 3D need quaternions, and every game and editor tests boxes against rays. |

## Text and data formats

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-152"></a>152 | Unicode | — | Normalization (NFC, NFD, NFKC, NFKD), splitting text into grapheme clusters and words, full case mapping and case folding, character categories, and display width. The tables are generated from the Unicode data files by a script in the repository, with the version stated; the ASCII case mapping of [02 §07.06.15](../design/02-memory/07.06-standard-collection-api/07.06.15-text-operations.md) stays beside it. In its own `stl` layer, because the tables are large ([02 §08.02.01](../design/02-memory/08.02-standard-library-layers/08.02.01-layers.md)). | 1–2 weeks | Medium | Medium | Comparing, cutting and upper-casing text that isn't ASCII gives wrong results without it. |
| <a id="row-144"></a>144 | Regular expressions | — | `Regexp.compile(pattern): Result<Regexp, RegexpError>`, then `match`, `find`, `findAll`, `replace`, `split` and capture groups by number and by name. A linear-time engine (an NFA simulation, no backtracking), so no backreferences and no look-around, and no pattern can take exponential time. The row settles the syntax's dialect, Unicode classes, and whether a constant pattern compiles during compilation once row 78 exists. In its own `stl` layer ([02 §08.02.01](../design/02-memory/08.02-standard-library-layers/08.02.01-layers.md)). | 2–3 weeks | High | High | Text matching without a hand-written scanner for each format. |
| <a id="row-142"></a>142 | CSV | — | `Csv.parse(text)` gives rows of fields, as a lazy sequence that borrows the text where a field needs no unquoting; `Csv.write`. Quoted fields, doubled quotes, a chosen separator, both line endings, an optional header row; an error names the line and column. In its own `stl` layer ([02 §08.02.01](../design/02-memory/08.02-standard-library-layers/08.02.01-layers.md)), which costs nothing when it is off. | 2–3 days | Low | Medium | The most common data file. |

## Collections

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-290"></a>290 | `for` over a deque, a heap and a bit set | — | `Deque.sequence` (front to back, by an index the step moves on), `PriorityQueue.sequence` (heap order) and `BitSet.sequence` (rising order), each over row 285's `Sequence.unfold`, so a `for` loop and the sequence steps take them as they take a `Vec`. Docs: 02 §07.06.16. | 1 day | Low | Medium | `Deque.asSlice` moves the elements to iterate them, and `BitSet.next` is a hand-written loop. |
| <a id="row-286"></a>286 | Looking up a map by a borrowed form of its key | — | `get`, `getMut`, `contains` and `remove` of the maps (02 §07.06.17) take a `K`, so a `String` key is looked up by a `String` and a literal costs an allocation. The row lets a `str` look up a `String` key (and a `Slice<T>` a `Vec<T>` one) with no allocation. It settles how: a type parameter may not stand for a type with no size of its own (01 §05.04.03), so a generic `get<Q>(key: Q)` can't take a `str`; one way is a stated trait for borrowed forms with a rule that lets its parameter be such a type. Equal borrowed and owned forms must hash alike (02 §07.06.12). | 3–5 days | Medium | Medium | Every lookup by a literal key, such as a JSON field by name, allocates. |

## Hashing, random numbers and cryptography

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-139"></a>139 | `Uuid` | — | A 16-byte `Uuid` with `Eq`, `Ord`, `Show` and hashing: `Uuid.parse(text)`, the hyphenated text form, `Uuid.random(mut random)` (version 4) and `Uuid.nil()`. The row decides whether version 7 (time-ordered, over `DateTime`, 02 §07.06.20) ships with it. | 1–2 days | Low | Medium | The usual identifier in files, databases and network protocols. |
| <a id="row-153"></a>153 | Cryptography | — | HMAC and HKDF over `Sha256` (02 §07.06.12), SHA-512, an authenticated cipher (ChaCha20-Poly1305, AES-GCM), key exchange (X25519), signatures (Ed25519), a password hash (Argon2id), a constant-time comparison, and secret random bytes from the system's entropy (the runtime's entropy read, 02 §07.06.13). The first decision is where the code comes from: the standard library needs no separate download (02 §08.02), so it is either a small audited C library compiled into the C runtime (`compiler/assets/runtime/`), or Struck code, which needs a rule that the compiler keeps a function constant-time and an outside review. No TLS and no certificates: they are the `tls` package (row 157). In its own `stl` layer ([02 §08.02.01](../design/02-memory/08.02-standard-library-layers/08.02.01-layers.md)). A bcrypt check, so a project can verify password hashes an older system wrote. | 2–3 weeks | High | Medium | Signing, encrypting and storing a password must not be written by each project. |

## Files, console and processes

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-246"></a>246 | Lint: a `BufferedWriter` dropped unflushed | — | A `W` warning where a `BufferedWriter` can reach its destructor on some path with no `flush` after its last `write`, so the panic of [02 §07.06.09](../design/02-memory/07.06-standard-collection-api/07.06.09-readers-and-writers.md) is found at check time. The ownership flow already knows each drop point; the row adds the per-path state "written since the last flush" and decides whether the rule names the type or a trait marker other buffered sinks can use. | 1–2 days | Medium | Low | A forgotten `flush` is a panic at run time instead of a warning in the editor. |
| <a id="row-217"></a>217 | The process's own CPU and memory figures | — | Two functions beside the process arguments and environment ([02 §07.06.10](../design/02-memory/07.06-standard-collection-api/07.06.10-process-and-environment.md)): the CPU time the process has used and the memory it holds. Layer `io`. | 1 day | Low | Low | A server shows its own load without a package. |
| <a id="row-167"></a>167 | OS signals and timers | [10](04-concurrency.md#row-10) | `OsSignal.listen(.Interrupt)` (also terminate, hang-up, suspend and resume) gives a receiver (row 10) that gets a value when the process is signalled, so a program closes its files before it exits; the handler itself only sets a flag. `Timer.after(duration)` and `Timer.every(duration)` give receivers the same way (`Duration`, 02 §07.06.20). The row settles what a target without signals does (Windows console events, `wasm32`) and how the interpreter scripts a signal (a new field of 04 §11.01.06 "Run inputs"). Named `OsSignal`, not `Signal`, which in interface code means a value that tells its readers when it changes. | 3–4 days | Medium | Medium | Ctrl+C stops a program cleanly, and work runs after a delay or at an interval. |

## Time

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-151"></a>151 | Time zones | — | `TimeZone.named("Europe/Istanbul")`, `TimeZone.local()` and a `ZonedDateTime` over `DateTime` (02 §07.06.20): offset at an instant, conversion both ways, the skipped and the repeated hour at a daylight-saving change as an explicit result. The zone data changes several times a year, so the library reads the system's zone database with `File` ([02 §07.06.21](../design/02-memory/07.06-standard-collection-api/07.06.21-files.md)) where there is one and never carries a copy that goes stale; the row settles what a target without one does (Windows, `wasm32`: the system's own interface, or data the project bundles). In its own `stl` layer ([02 §08.02.01](../design/02-memory/08.02-standard-library-layers/08.02.01-layers.md)). | 1–2 weeks | High | Medium | A time shown to a person is a local time. |

## Network

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-147"></a>147 | UDP sockets | — | `UdpSocket.bind`, `sendTo`, `receiveFrom`, `connect`, with a receive timeout as a `Duration` (02 §07.06.20). Blocking calls with the `block` effect. The interpreter has no network: the row decides between refusing the calls and a loopback inside one run. Layer `net`. | 3–4 days | Medium | Medium | Games, DNS and discovery use datagrams, and QUIC (row 150) runs on them. |
| <a id="row-148"></a>148 | TCP sockets | — | `TcpListener.bind` and `accept`; `TcpStream.connect`, read and write as a `Reader` and a `Writer` ([02 §07.06.09](../design/02-memory/07.06-standard-collection-api/07.06.09-readers-and-writers.md)), shutdown, timeouts, and the no-delay option. Blocking calls, one thread per connection. Layer `net`. | 1 week | Medium | High | Clients and servers of almost every network protocol. |
| <a id="row-149"></a>149 | Non-blocking sockets and a poller | [11](04-concurrency.md#row-11), [147](#row-147), [148](#row-148) | A readiness poller (epoll on Linux, one interface for the other targets' equivalents) and non-blocking modes for `UdpSocket`, `TcpListener` and `TcpStream`, wired into row 11's executor so a task that waits on a socket gives up its thread. | 1–2 weeks | High | Medium | A server with thousands of connections can't spend a thread on each. |

