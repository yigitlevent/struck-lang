# Official packages

[Roadmap](00-index.md)

Packages the Struck project maintains outside the standard library: a project names one in `dependencies` and refers to its names qualified (06 §15.12).

## Data format packages

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-158"></a>158 | Compression | — | The package `compress`: gzip, zlib and zstd, each over a `Slice<u8>` at once and as a stream. The row decides between wrapping the C libraries (over raw pointers, 02 §06.06; about 1 week) and Struck code (3–4 weeks). | 1–4 weeks | Medium | Medium | HTTP bodies, archives and many file formats are compressed. |
| <a id="row-177"></a>177 | Markdown | — | The package `markdown`: parse CommonMark into a tree and render it to HTML; tables and task lists as stated extensions. | 1–2 weeks | Medium | Low | Documentation and content are written in it; row 30's generator can use it. |
| <a id="row-165"></a>165 | Serialization into a project's types | — | The package `serde`: decode JSON ([02 §07.06.22](../design/02-memory/07.06-standard-collection-api/07.06.22-json.md)) and the other formats' values straight into a record or a union, and encode back, with errors that name the field. It walks a type's fields with a field loop ([01 §05.10](../design/01-foundation/05.10-field-loops.md)). Per-field rules: a different name in the data, a default when the field is absent, skipping a field, the tag of a union, and refusing unknown fields. | 1–2 weeks | High | High | No hand-written code to read each field out of a `Json` value. |

## Network and web packages

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-157"></a>157 | TLS | [#41](https://github.com/yigitlevent/struck-lang/issues/41) | The package `tls`: a `TlsStream` over issue #41's `TcpStream` for clients and servers, certificate checking against the system's trust store, ALPN and server names, over an existing C library the row picks. Never written in Struck. Also making a self-signed certificate, and a verifier the program supplies (pin a key, or accept a peer's certificate after another check). | 2 weeks | High | High | HTTPS, databases and mail all run over TLS. |
| <a id="row-150"></a>150 | QUIC | [149](02-standard-library.md#row-149) | The package `quic`: Struck types and functions (`quic:Endpoint`, `quic:Connection`, `quic:Stream`) over an existing C library through FFI; the row picks it (ngtcp2 with a TLS library, or MsQuic). Never written in Struck: QUIC holds TLS 1.3 inside it (certificates, AES-GCM, ChaCha20-Poly1305, X25519), and that code must be audited code. It is a package, not a standard-library layer, because it needs a C library on the machine, and the standard library needs no separate download (02 §08.02). Raw pointers (02 §06.06) hold the library's handles. A connection reports its round-trip time, loss and byte counts. | 2–3 weeks | High | Medium | HTTP/3 and low-latency protocols run on QUIC. |
| <a id="row-161"></a>161 | HTTP client and server | [149](02-standard-library.md#row-149), [157](#row-157), [#135](https://github.com/yigitlevent/struck-lang/issues/135) | The package `http`, written in Struck: HTTP/1.1 requests and responses, headers, chunked bodies, keep-alive, redirects and timeouts for the client; a server with routing by method and path over row 149's poller. HTTPS through row 157; compressed bodies when row 158 is present. Server middleware: cookies, signed sessions with a store the program supplies, CORS, security headers and rate limiting; and forwarding a request to another server (a reverse proxy). | 3–4 weeks | High | High | Web APIs and web servers. |

## Database packages

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-156"></a>156 | SQLite | — | The package `sqlite` over the SQLite C library, whose single source file is built with the package: open, prepared statements, typed parameters and columns, transactions, errors as a `Result`. The SQLite source is built through the manifest's `c_sources` ([05 §14.01.08](../design/05-tooling/14.01-command-line-interface/14.01.08-the-project-manifest.md#linking-c-code)). | 1–2 weeks | Medium | High | A database in a file, with nothing to install. |

## Graphics and interface packages

| # | Item | Preq. | Work | Estimate | Complexity | Impact | Why it matters |
| --- | --- | --- | --- | --- | --- | --- | --- |
| <a id="row-223"></a>223 | A desktop window that shows a web page | — | The package `webview` over the system's web view on each desktop target: open a window, load a page, and pass messages between the page and the program. | 1–2 weeks | High | Medium | A web client ships as a desktop program. |
| <a id="row-178"></a>178 | Color | — | The package `color`: `Rgb`, `Rgba`, `Hsl`, `Hsv` and linear RGB types, conversions between them and the sRGB curve, hex text, blending, interpolation in a stated space. Its first version is `packages/color/`; this row finishes it. | 2–3 days | Low | Low | Graphics, user interfaces and the `terminal` package name colors. |
| <a id="row-181"></a>181 | Images | [158](#row-158) | The package `image`: decode and encode PNG and JPEG over a reader and a writer ([02 §07.06.09](../design/02-memory/07.06-standard-collection-api/07.06.09-readers-and-writers.md)), a pixel buffer with a stated format, resize and crop. PNG's zlib comes from row 158. A file's stated size is checked against a limit before anything is allocated. | 2–3 weeks | High | Medium | Programs that load textures, make thumbnails or write charts. |
| <a id="row-219"></a>219 | Draw with the GPU | [21](06-targets.md#row-21), [206](01-language.md#row-206), [363](06-targets.md#row-363) | The package `gpu`: bindings over the browser's WebGPU (through row 21) and over a native C library with the same interface. Row 206 gives the layouts of the records sent to the GPU. A pipeline takes shaders written in Struck (row 363), or a WGSL text. | 3–4 weeks | Very high | High | No renderer can be written in Struck without it. |
| <a id="row-237"></a>237 | UI components for the browser | [21](06-targets.md#row-21), [22](06-targets.md#row-22) | The package `ui-web`, the browser's backend for `packages/ui` on `wasm32-browser`. It turns the diff between two element trees into DOM patches, sent through row 21's interop in one crossing per frame, and DOM events into the program's messages. CSS lays out the page, text fields are the browser's own, the accessibility tree becomes ARIA roles, and `ui`'s actions (timers, HTTP, the clipboard, storage) use the browser's. `ui` itself needs no change to its programs: its `update` and `view` are the ones every front end runs. | 2–3 weeks | High | High | A browser client is written in Struck, with no hand-written DOM glue in each program, and its state and views are the ones a terminal or desktop front end can use. |
| <a id="row-220"></a>220 | Draw text with the GPU | [219](#row-219) | The package `gputext` over an existing C library that shapes and rasterizes text. It fills a glyph atlas that row 219 draws from. Rotation and outlines are stated features. | 2 weeks | High | Medium | Labels and interface text in a renderer. |
| <a id="row-227"></a>227 | Thick lines, sprite batching and a pan-and-zoom camera | [219](#row-219) | The package `draw2d`, written in Struck on top of row 219 and the prelude's `Vector2D`: lines with a width and round joins, sprites packed into an atlas and drawn in one batch per layer with a per-sprite tint, and a 2D camera that pans and zooms. | 1–2 weeks | Low | Medium | Maps, diagrams and 2D games need all three. |
