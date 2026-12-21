# Standard library

[Roadmap](00-index.md)

## Vectors and geometry

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-141"></a>141 | Matrices | — | `Matrix2`, `Matrix3` and `Matrix4`: identity, multiplication with a matrix and with a vector, transpose, determinant, inverse (an `Option`), and the 4×4 builders (translation, rotation, scale, perspective, look-at). Column major, each column a vector. No general `Matrix<T, R, C>`: a program that needs one writes it with constant parameters (01 §05.06.06). | 3–4 days | Medium | Medium | Transforms in graphics and small linear systems. |
| <a id="row-171"></a>171 | Quaternions and geometry | [141](#row-141) | `Quaternion<T>`: from an axis and an angle, from and to a rotation matrix (row 141), multiplication, rotating a vector, `slerp`. Shapes over `Vector2D` and `Vector3D`: `Rect`, `Box3D` (axis-aligned), `Circle`, `Sphere`, `Ray`, `Plane`, with contains, intersects, a ray's hit distance, and union. | 1 week | Medium | Medium | Rotations in 3D need quaternions, and every game and editor tests boxes against rays. |

## Text and data formats

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-152"></a>152 | Unicode | — | Normalization (NFC, NFD, NFKC, NFKD), splitting text into grapheme clusters and words, full case mapping and case folding, character categories, and display width. The tables are generated from the Unicode data files by a script in the repository, with the version stated; the ASCII case mapping of [02 §07.06.15](../design/02-memory/07.06-standard-collection-api/07.06.15-text-operations.md) stays beside it. In its own `stl` layer, because the tables are large ([02 §08.02.01](../design/02-memory/08.02-standard-library-layers/08.02.01-layers.md)). | 1–2 weeks | Medium | Medium | Comparing, cutting and upper-casing text that isn't ASCII gives wrong results without it. |
| <a id="row-144"></a>144 | Regular expressions | — | `Regexp.compile(pattern): Result<Regexp, RegexpError>`, then `match`, `find`, `findAll`, `replace`, `split` and capture groups by number and by name. A linear-time engine (an NFA simulation, no backtracking), so no backreferences and no look-around, and no pattern can take exponential time. The row settles the syntax's dialect, Unicode classes, and whether a constant pattern compiles during compilation, as a computed global does ([01 §04.01](../design/01-foundation/04.01-syntax.md)). In its own `stl` layer ([02 §08.02.01](../design/02-memory/08.02-standard-library-layers/08.02.01-layers.md)). | 2–3 weeks | High | High | Text matching without a hand-written scanner for each format. |

## Hashing, random numbers and cryptography

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-153"></a>153 | Cryptography | — | HMAC and HKDF over `Sha256` (02 §07.06.12), SHA-512, an authenticated cipher (ChaCha20-Poly1305, AES-GCM), key exchange (X25519), signatures (Ed25519), a password hash (Argon2id), a constant-time comparison, and secret random bytes from the system's entropy (the runtime's entropy read, 02 §07.06.13). The first decision is where the code comes from: the standard library needs no separate download (02 §08.02), so it is either a small audited C library compiled into the C runtime (`compiler/assets/runtime/`), or Struck code, which needs a rule that the compiler keeps a function constant-time and an outside review. No TLS and no certificates: they are the `tls` package (row 157). In its own `stl` layer ([02 §08.02.01](../design/02-memory/08.02-standard-library-layers/08.02.01-layers.md)). A bcrypt check, so a project can verify password hashes an older system wrote. | 2–3 weeks | High | Medium | Signing, encrypting and storing a password must not be written by each project. |

## Files, console and processes

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-167"></a>167 | OS signals and timers | — | `OsSignal.listen(.Interrupt)` (also terminate, hang-up, suspend and resume) gives a channel's `Receiver` (03 §10.01.07) that gets a value when the process is signalled, so a program closes its files before it exits; the handler itself only sets a flag. `Timer.after(duration)` and `Timer.every(duration)` give receivers the same way (`Duration`, 02 §07.06.20). The row settles what a target without signals does (Windows console events, `wasm32`) and how the interpreter scripts a signal (a new field of 04 §11.01.06 "Run inputs"). Named `OsSignal`, not `Signal`, which in interface code means a value that tells its readers when it changes. | 3–4 days | Medium | Medium | Ctrl+C stops a program cleanly, and work runs after a delay or at an interval. |

## Network

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-149"></a>149 | Non-blocking sockets and a poller | [11](04-concurrency.md#row-11), [#40](https://github.com/yigitlevent/struck-lang/issues/40), [#41](https://github.com/yigitlevent/struck-lang/issues/41) | A readiness poller (epoll on Linux, one interface for the other targets' equivalents) and non-blocking modes for `UdpSocket`, `TcpListener` and `TcpStream`, wired into row 11's executor so a task that waits on a socket gives up its thread. | 1–2 weeks | High | Medium | A server with thousands of connections can't spend a thread on each. |

