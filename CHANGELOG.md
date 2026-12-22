# Changelog

## [0.7.0](https://github.com/yigitlevent/struck-lang/compare/struck-v0.6.0...struck-v0.7.0) (2026-12-22)


### Features

* terminal package, ui widgets, borrow fixes and parallel CI ([ac71549](https://github.com/yigitlevent/struck-lang/commit/ac71549e1fb3f041f1184f2b73c272a89f4879a5))


### Bug fixes

* call a C function named struck_ from an interpreted run ([cfb21a7](https://github.com/yigitlevent/struck-lang/commit/cfb21a7c51399c97d6474ea2c964a542bba2c346)), refs [#119](https://github.com/yigitlevent/struck-lang/issues/119)
* compile the C runtime in a folder of its own, so threads can't share one ([2ddc7dc](https://github.com/yigitlevent/struck-lang/commit/2ddc7dc0e37f63d4ed6019a43fe98f2c32c86e95))
* don't count what follows a let-else as a nested block ([05b79ab](https://github.com/yigitlevent/struck-lang/commit/05b79ab67f39c6300fd30da0b049d3e6a5a9ba92))
* let a trait method's result view its receiver and every argument ([93c0c88](https://github.com/yigitlevent/struck-lang/commit/93c0c881cce644ec39279af847ca9442c1ef29b6)), refs [#118](https://github.com/yigitlevent/struck-lang/issues/118)
* use the type an impl gives Self.Out in its trait's methods ([e3ab126](https://github.com/yigitlevent/struck-lang/commit/e3ab126c80b61ee1a079fb47cb556f8fc3453d2f))

## [0.6.0](https://github.com/yigitlevent/struck-lang/compare/struck-v0.5.1...struck-v0.6.0) (2026-12-22)


### ⚠ BREAKING CHANGES

* `==` on a prelude type outside that list and without an `Eq` impl, such as `PriorityQueue`, `Cell` or `Mutex`, is T0051.
* releases have no Intel macOS (x86_64-apple-darwin) archive. Building from source needs a released `struck` (or any struck that builds compiler/) instead of a Rust toolchain.
* `c ? a : b` no longer parses; write `if (c) { a } else { b }`.

### Features

* accept a release such as `0.6.0` in a manifest's `struck` field ([ba6186d](https://github.com/yigitlevent/struck-lang/commit/ba6186da780526304f1bc307077fc7d5770e2db1))
* add channels that move values between threads ([1d286f0](https://github.com/yigitlevent/struck-lang/commit/1d286f05bc8f9b480d5eb8dd4ab6a48df303c4f1))
* add Condvar, a condition variable over a mutex's guard ([1403309](https://github.com/yigitlevent/struck-lang/commit/1403309436dfc9cb59fac9d105657fffaa51960c))
* add Deque, PriorityQueue, BitSet and Reverse to the standard library ([42204fe](https://github.com/yigitlevent/struck-lang/commit/42204feb46412f7d06574851683d7860b6b98513))
* add fixed decimals, padding and part formats in string literals ([efe88a6](https://github.com/yigitlevent/struck-lang/commit/efe88a6ae03fe83999c3822310f0f5699064a32e))
* add maps, sets and Sequence.unfold to the standard library ([d17fb45](https://github.com/yigitlevent/struck-lang/commit/d17fb451ba8844934dad6af7ec29b1af872e09bf))
* add text operations and number parsing ([5440d7e](https://github.com/yigitlevent/struck-lang/commit/5440d7e9b9fc6152818a6af154897a16fe4bf7f1))
* add the net layer with IpAddress, SocketAddress and Net.lookup ([bbfc72e](https://github.com/yigitlevent/struck-lang/commit/bbfc72e7633feb56831cd1fa3329725f5c7b6ad8))
* add the package manager ([d8439df](https://github.com/yigitlevent/struck-lang/commit/d8439df01bb26a7a286561ca6273f95f78432f90))
* add thread pools, an executor and tasks ([3b4cecd](https://github.com/yigitlevent/struck-lang/commit/3b4cecdaa5affad39f6edcebcb1d171f77bc5bd9))
* add type descriptors and field loops ([dd4f19a](https://github.com/yigitlevent/struck-lang/commit/dd4f19a45f66a8b659552d865e0559e2d354303d))
* add Vector2D, Vector3D and Vector4D, and give Float the Neg operator ([80e553d](https://github.com/yigitlevent/struck-lang/commit/80e553d1526b065271130b939749e45787bc5cb5))
* answer the language server's requests without waiting for a check ([1d2e225](https://github.com/yigitlevent/struck-lang/commit/1d2e225c708d553c6d0ec2adfa6c9d39fa910679)), refs [#107](https://github.com/yigitlevent/struck-lang/issues/107)
* build and run programs for ARM64 Linux ([db46049](https://github.com/yigitlevent/struck-lang/commit/db46049fcc883b73e950475605b9c56e3fee053e))
* build for macOS and Windows ([dd745fd](https://github.com/yigitlevent/struck-lang/commit/dd745fd4b9e405056bd4d525ef4654fd78681728))
* build the compiler with itself on Linux ([3cc2e8f](https://github.com/yigitlevent/struck-lang/commit/3cc2e8f59a049b517a7fad5f406e766d42ad8578))
* build, test and release struck without Rust ([b475ef4](https://github.com/yigitlevent/struck-lang/commit/b475ef4b74ba290aa9e1efa2a52432d58fcbb401))
* call C from an interpreted run through a helper clang builds ([10e33de](https://github.com/yigitlevent/struck-lang/commit/10e33deb0ce2fa648fecd104b86a8d4a858df36d))
* check a session's body edits incrementally ([db0f754](https://github.com/yigitlevent/struck-lang/commit/db0f754e4fd541b7fb64b477bfd2091160e61e03))
* check, lower and inspect constant parameters ([a8d9455](https://github.com/yigitlevent/struck-lang/commit/a8d9455b7fdf538d1025c540003093479a379350))
* child processes in the standard library ([8ba082e](https://github.com/yigitlevent/struck-lang/commit/8ba082e975802c55b4c0ef9a843386da3af3c0e9))
* child processes, a release in `struck`, and union-method fixes ([a1a5fa7](https://github.com/yigitlevent/struck-lang/commit/a1a5fa7d3fa22df46a454dee9c3a7ffa4816c74a))
* compare each stage of the Struck compiler with this one ([b734ee7](https://github.com/yigitlevent/struck-lang/commit/b734ee79e1b22e367d2d39a908dba2dfeb8a0236))
* complete keywords by where the cursor is ([f8d85c9](https://github.com/yigitlevent/struck-lang/commit/f8d85c9648f3b0ac2a7bc6b675fdf30e81f8bcb5)), refs [#108](https://github.com/yigitlevent/struck-lang/issues/108)
* compute immutable globals during compilation ([a94e211](https://github.com/yigitlevent/struck-lang/commit/a94e211efdc1874f07d30db2ad87c03bad24ebb7))
* console input, standard error and standard output as a writer ([4cd7ecd](https://github.com/yigitlevent/struck-lang/commit/4cd7ecdc3cda31019e25139746c52a9fd15402db))
* declare the Rust compiler's types in the Struck compiler ([ae187a7](https://github.com/yigitlevent/struck-lang/commit/ae187a7d5ea84ed0309ef1f86ba9b030bc55d8a3))
* durations, instants, sleep, and calendar dates and times ([b33431b](https://github.com/yigitlevent/struck-lang/commit/b33431bfdceb0a407378aca8e61932e41eb35da6))
* durations, instants, sleep, and calendar dates and times ([c397e0a](https://github.com/yigitlevent/struck-lang/commit/c397e0a6b718cc977228a88b63d947b099ed2c69))
* else if chains replace the ?: conditional ([facb957](https://github.com/yigitlevent/struck-lang/commit/facb957c775284a10c1a070c05ea39e6ad34cf25))
* give `T: Number` arithmetic and add an open `Sum` trait ([6ad614d](https://github.com/yigitlevent/struck-lang/commit/6ad614dfb61e73890b596bec9219d8e8814d170d))
* give Directory.createNew to claim a folder ([e313609](https://github.com/yigitlevent/struck-lang/commit/e31360983e613cbd84eb0efa6e7db4b0476a67e8))
* give the architecture a program runs on with Env.architecture() ([742194d](https://github.com/yigitlevent/struck-lang/commit/742194dab13b1a4e920267e2d5eb36e8ca5ea47d))
* keep a run's state across saves with struck run --watch --keep-state ([2802469](https://github.com/yigitlevent/struck-lang/commit/28024697dc96393241393716c527cfd15451e00b))
* let a package link C code through its manifest ([05ea380](https://github.com/yigitlevent/struck-lang/commit/05ea380ea921073cf693a02ef41747292a74847e))
* parse constant parameters and arguments ([4af865a](https://github.com/yigitlevent/struck-lang/commit/4af865a5edce7a13543c19219d5ff5c784a1bc57))
* paths and directories in the standard library ([2a88387](https://github.com/yigitlevent/struck-lang/commit/2a883874bcb85acce7297d1f6e2913b13f062bfc))
* port layout, FFI, the semantic model and the driver to Struck ([2f12fee](https://github.com/yigitlevent/struck-lang/commit/2f12fee693745e9e9c4b213755dee84a5f90feff))
* port LLVM text and the native build to Struck ([6e0787e](https://github.com/yigitlevent/struck-lang/commit/6e0787e5e27e6b19346aed25633d360922f05864))
* port the command line to Struck ([89f8ce5](https://github.com/yigitlevent/struck-lang/commit/89f8ce52182dbe72c9ae7aac3306bc26c919fdf9))
* port the effects pass to Struck ([05feeb9](https://github.com/yigitlevent/struck-lang/commit/05feeb95457b91f850bc824773fb8513426ad9d4))
* port the formatter and the resolver to Struck ([1a8726c](https://github.com/yigitlevent/struck-lang/commit/1a8726c295060483d865e26222eebf95a67c6530))
* port the interpreter and the test runner to Struck ([b310fab](https://github.com/yigitlevent/struck-lang/commit/b310fab6ccfa98177e8d52d02a1cb666fa71de35))
* port the IR, lowering and the optimizer to Struck ([c68c330](https://github.com/yigitlevent/struck-lang/commit/c68c3302631862de03e71c8707010656662c1155))
* port the ownership pass to Struck ([a0b9709](https://github.com/yigitlevent/struck-lang/commit/a0b9709666ae10e009904e378ed3ba9709a19937))
* port the SAI, JSON-RPC and language server to Struck ([375e289](https://github.com/yigitlevent/struck-lang/commit/375e2894062148b359e332e78a5bd76ad283134b))
* port the type checker to Struck ([547433b](https://github.com/yigitlevent/struck-lang/commit/547433bd18003670431495fc183ed16775df8dc3))
* read and write files ([1ee2a76](https://github.com/yigitlevent/struck-lang/commit/1ee2a762fc0aa0b097a3bfa3b1ea1b8362b5ebbf))
* read and write JSON ([40a5577](https://github.com/yigitlevent/struck-lang/commit/40a55779888d634b6468f05c31ff706c8fbd029f))
* recheck when files change outside the editor ([47ca039](https://github.com/yigitlevent/struck-lang/commit/47ca039493fdfd22f8be2a25ada9806703cdd569))
* run a project's main in the interpreter with struck run --interpreted ([b03dec5](https://github.com/yigitlevent/struck-lang/commit/b03dec5e9f0695b7108e7b8c46456d1b1dbd987d))
* run every test with the Struck compiler; faster check, editor and builds ([92a3fb1](https://github.com/yigitlevent/struck-lang/commit/92a3fb17e618b817ef9d8ae087d9fdec60cc58d5))
* run tests natively ([06bc1b2](https://github.com/yigitlevent/struck-lang/commit/06bc1b2c6507ec756b7dc82c0bb407424c056ebf))
* run tests on an interpreter of the typed IR ([9d018ed](https://github.com/yigitlevent/struck-lang/commit/9d018ed8a45b51e4f6c867a20d5651fe21e2eadf))
* run the project again on each save with struck run --interpreted --watch ([22abc5d](https://github.com/yigitlevent/struck-lang/commit/22abc5defaf37c7a1c55c7cd8bc8c37b3f1c1d8f))
* save semantic tokens, hints and names with the saved check ([a33764c](https://github.com/yigitlevent/struck-lang/commit/a33764cf25b782440cb32bd7e31d5aeb9beb7d3f)), refs [#110](https://github.com/yigitlevent/struck-lang/issues/110)
* **stl:** sort, search and more sequence operations ([edf8bae](https://github.com/yigitlevent/struck-lang/commit/edf8bae114bfe2f8c6fbb16b333b66df5530287d))
* write the lexer, source files and diagnostics in Struck ([f9d47b7](https://github.com/yigitlevent/struck-lang/commit/f9d47b752bd1e86a48a00450fd2367af006a63e4))
* write the parser and the project loader in Struck ([4cac175](https://github.com/yigitlevent/struck-lang/commit/4cac1753eb4418f4201ea1e38f6f4c32d5ec7721))


### Bug fixes

* a temporary `Vec` given to a read parameter that wants a slice now ([b310fab](https://github.com/yigitlevent/struck-lang/commit/b310fab6ccfa98177e8d52d02a1cb666fa71de35))
* a union that holds itself through a `Vec` of records now builds ([40a5577](https://github.com/yigitlevent/struck-lang/commit/40a55779888d634b6468f05c31ff706c8fbd029f))
* a unit variant adopts only a schema of its union's module ([7200d8e](https://github.com/yigitlevent/struck-lang/commit/7200d8e60ca5c877b1eadcce7d9b56596095c300))
* accept a function name passed to a dyn Fn parameter ([4852b6a](https://github.com/yigitlevent/struck-lang/commit/4852b6a47248c18ce0cb9bc12e6fea90ad5b145f)), refs [#23](https://github.com/yigitlevent/struck-lang/issues/23)
* build a mut String's length and a backslash character natively ([2b520ee](https://github.com/yigitlevent/struck-lang/commit/2b520eef9783d563f312fee729a228590db36e41))
* build and run the command-line tests' programs for the host on Windows ([73656df](https://github.com/yigitlevent/struck-lang/commit/73656dfbc97c6be5b282a1b2e0088f2b8907b8e3))
* build native tests for the machine they run on ([f775a7a](https://github.com/yigitlevent/struck-lang/commit/f775a7a483c229bc9e9eebb9d174ed8c623c84c3))
* build programs that run here for this machine ([3046e95](https://github.com/yigitlevent/struck-lang/commit/3046e951851de68e66fa3c17d8ec89905a6973d3))
* build stages 2 and 3 on macOS and Windows ([114e70d](https://github.com/yigitlevent/struck-lang/commit/114e70dea3cf8454b99afd581d685d4a509bbf97))
* build the compiler on macOS and Windows ([5d1c28a](https://github.com/yigitlevent/struck-lang/commit/5d1c28a805a54e57ed510c3806ea93bee6fbf016))
* call a Box&lt;dyn Fn&gt; through a view ([88f19a0](https://github.com/yigitlevent/struck-lang/commit/88f19a052243e4f593668c9a76857e4a33e13d40)), refs [#113](https://github.com/yigitlevent/struck-lang/issues/113)
* call a move closure that only reads through a read Fn parameter ([bf674ec](https://github.com/yigitlevent/struck-lang/commit/bf674ec561cec40a5ef277ddfa747cb8e8e344f7)), refs [#82](https://github.com/yigitlevent/struck-lang/issues/82)
* call a union method on a variant written as a path ([1f37005](https://github.com/yigitlevent/struck-lang/commit/1f370051dbab76c8f945291b4c99b804b7ca0e81))
* check a text slice's ends in constant time ([6acbc5b](https://github.com/yigitlevent/struck-lang/commit/6acbc5b823a6263b59de3a0c356396fdfec07789))
* check an Fn bound's limit when the generic reads the function ([8b99610](https://github.com/yigitlevent/struck-lang/commit/8b99610412f5dbc5e28c372cb9d6f982f512deb2)), refs [#112](https://github.com/yigitlevent/struck-lang/issues/112)
* check types that share their parts in linear time ([932930b](https://github.com/yigitlevent/struck-lang/commit/932930b747a164674b8fbc7592181edb6c006777))
* claim each scratch and test folder so threads never share one ([22ae07e](https://github.com/yigitlevent/struck-lang/commit/22ae07e2ef250a2ee36a93d57148cfd8b02a4828))
* compare maps and sets by their entries ([d910837](https://github.com/yigitlevent/struck-lang/commit/d910837b05760dcae541d9a560672e48fb9950c3))
* complete from the last check, and a match arm's variants after its `|` ([fe80de5](https://github.com/yigitlevent/struck-lang/commit/fe80de50ddbdec627a676821b39c80991e2fe7d4))
* destroy a Vec.from temporary lent to a call ([c7d1a2c](https://github.com/yigitlevent/struck-lang/commit/c7d1a2c4e0955632abfc942dce7a515a6ca385f2))
* drop the check before the native tests run ([d2ce863](https://github.com/yigitlevent/struck-lang/commit/d2ce863d38f260a78c3bc8c3443ca04046330452))
* find a path package's lock entry on Windows, and link Windows reproducibly ([00b525a](https://github.com/yigitlevent/struck-lang/commit/00b525a7595ff0a7ec67fc810ae3e3cf1ca2197b))
* find the compiler's prelude through the language server on Windows ([4833127](https://github.com/yigitlevent/struck-lang/commit/48331273bb2a98b4060cfda0daaf9b42589c0282))
* find the functions that may call themselves in linear time ([89f8ce5](https://github.com/yigitlevent/struck-lang/commit/89f8ce52182dbe72c9ae7aac3306bc26c919fdf9))
* find the second stage with .exe on Windows ([a94d2f5](https://github.com/yigitlevent/struck-lang/commit/a94d2f55c5fc5665739592edbc2c4a7e20b708ff))
* flush only standard output and error before starting a child ([1172b74](https://github.com/yigitlevent/struck-lang/commit/1172b74a6ad817c0d578ac1a35526b9ef981e529))
* format and offer quick fixes without waiting for a check ([7feeac5](https://github.com/yigitlevent/struck-lang/commit/7feeac53b57401dd776582a919ffbee3a03d0e6b)), refs [#91](https://github.com/yigitlevent/struck-lang/issues/91)
* give a str parameter the view a generic call returns ([8602c09](https://github.com/yigitlevent/struck-lang/commit/8602c09f3655e20d9df4ebd75e34af928cbd8c94))
* give Eq only to the prelude types that compare by value ([bccc909](https://github.com/yigitlevent/struck-lang/commit/bccc9090035db3623d835c75f55d8af2d38fc718))
* indent block statements inside a match arm's body ([3243f50](https://github.com/yigitlevent/struck-lang/commit/3243f503a200cf9b83b181750c89404b094962ce))
* index user types natively, view sub-slices in predicates, keep callback loans, speed up resolve and the semantic model ([7f93d12](https://github.com/yigitlevent/struck-lang/commit/7f93d12e74b337aa5f9a46c61c921297526a951a))
* keep only a session's newest check, and none of text tried out ([8848dcd](https://github.com/yigitlevent/struck-lang/commit/8848dcddfb871454a8629b66f62ed78afd4da824))
* match a method's receiver by view ([f26bfa8](https://github.com/yigitlevent/struck-lang/commit/f26bfa8c7d5fd5df28dcc7e948a3ed859c129952))
* match the Struck compiler's outputs to the Rust compiler's ([9ef1232](https://github.com/yigitlevent/struck-lang/commit/9ef1232900fce0f991ca2a968182d49daa3136bc))
* move cross-check keys a local by its declaration ([ff95876](https://github.com/yigitlevent/struck-lang/commit/ff95876eedb17498ca656a5c871bd692c3c182bb))
* name a package with a - by writing _ in source ([74e41fb](https://github.com/yigitlevent/struck-lang/commit/74e41fbf51f4a271474c417bd674a8386a66fdea)), refs [#115](https://github.com/yigitlevent/struck-lang/issues/115)
* read a field of a temporary Rc natively ([3c02212](https://github.com/yigitlevent/struck-lang/commit/3c0221264205257a602c5cfbf04d2e0b347f02b9)), refs [#80](https://github.com/yigitlevent/struck-lang/issues/80)
* read a returned view behind a type alias ([44ec0bb](https://github.com/yigitlevent/struck-lang/commit/44ec0bb6d91b4c3cc7983f60d7becda3abe2b9cb)), refs [#24](https://github.com/yigitlevent/struck-lang/issues/24)
* read the host's architecture and system from Env, not uname ([bf6ca1f](https://github.com/yigitlevent/struck-lang/commit/bf6ca1ff8045718b90919466d9d7f7357a4c4d65)), refs [#79](https://github.com/yigitlevent/struck-lang/issues/79)
* reject a borrow of a temporary that outlives its statement ([2b47d28](https://github.com/yigitlevent/struck-lang/commit/2b47d282977316badf56ea1658373fe4240c93b0)), refs [#85](https://github.com/yigitlevent/struck-lang/issues/85)
* reject a temporary's view kept inside a value or reached by field ([79cd43b](https://github.com/yigitlevent/struck-lang/commit/79cd43b288da61e457255b4604a6fa45749669f3)), refs [#87](https://github.com/yigitlevent/struck-lang/issues/87)
* report a stack overflow as an abort ([fc245e8](https://github.com/yigitlevent/struck-lang/commit/fc245e840a987670ca0dfc359d19808475bcacbc))
* report a Windows crash as one, and read Windows file URIs ([ad250ab](https://github.com/yigitlevent/struck-lang/commit/ad250aba50153bd9c997a6c7bebb3e1b7e66e283))
* run harness programs on Windows without timeout, and report a stack overflow there ([8f7ad39](https://github.com/yigitlevent/struck-lang/commit/8f7ad39426556e529ef975a8581dd56c255140bf))
* SAI usage examples give a generic record's fields the record's ([80e553d](https://github.com/yigitlevent/struck-lang/commit/80e553d1526b065271130b939749e45787bc5cb5))
* stop a running check when newer text arrives in the editor ([eb21a6a](https://github.com/yigitlevent/struck-lang/commit/eb21a6a36a37e3dcaa113e38e061eeaa0e479c17)), refs [#92](https://github.com/yigitlevent/struck-lang/issues/92)
* str methods on a parameter given a String run in the interpreter ([bbfc72e](https://github.com/yigitlevent/struck-lang/commit/bbfc72e7633feb56831cd1fa3329725f5c7b6ad8))
* the native backend compares arrays element by element ([bbfc72e](https://github.com/yigitlevent/struck-lang/commit/bbfc72e7633feb56831cd1fa3329725f5c7b6ad8))
* union methods on a value typed as one variant ([5a14be0](https://github.com/yigitlevent/struck-lang/commit/5a14be02a629eef606eecd6533fdd0c36c17c498))
* usage examples build values through the type's own functions ([b33431b](https://github.com/yigitlevent/struck-lang/commit/b33431bfdceb0a407378aca8e61932e41eb35da6))
* usage examples build values through the type's own functions ([c397e0a](https://github.com/yigitlevent/struck-lang/commit/c397e0a6b718cc977228a88b63d947b099ed2c69))
* write Windows paths safely in the test helpers ([99f168c](https://github.com/yigitlevent/struck-lang/commit/99f168c0f0867f2164bf32dd938eca7070888e4c))


### Performance

* build four project-wide tables once per check ([af97166](https://github.com/yigitlevent/struck-lang/commit/af97166f0369d8f0d08e82c9fde91dc891a3eaab))
* check declarations in linear time, cache native test builds, keep prelude positions out of goldens ([2009f81](https://github.com/yigitlevent/struck-lang/commit/2009f81bec231950e9a97d88e9cfe81e9d2383d6))
* encode a code.check result once for all its pages ([d88cb94](https://github.com/yigitlevent/struck-lang/commit/d88cb94e488e3c421a763c460ec4bbc430a4d20d))
* free replaced checks after the result is out ([4708eb6](https://github.com/yigitlevent/struck-lang/commit/4708eb6539036631c1f5861aab8717d9608e9720)), refs [#105](https://github.com/yigitlevent/struck-lang/issues/105)
* keep the effects pass's walk of unedited modules across body edits ([cc502d3](https://github.com/yigitlevent/struck-lang/commit/cc502d33c563ba4e6793ca94bd5cc69f82e3ced7)), refs [#101](https://github.com/yigitlevent/struck-lang/issues/101)
* run again only the pure tests a body edit reaches ([4c6a938](https://github.com/yigitlevent/struck-lang/commit/4c6a938e78278d72543ec437564f3281217be91c))
* run the test suite in under three minutes ([9cc1e03](https://github.com/yigitlevent/struck-lang/commit/9cc1e035d2d0f939e002e412009ffc9e3d20be75))
* share the declarations with the body-checking workers ([28cd094](https://github.com/yigitlevent/struck-lang/commit/28cd0940378b16428597a8d328d9dc1c2e5d9cf5))
* share the typed expressions with the ownership lookups ([1ef857e](https://github.com/yigitlevent/struck-lang/commit/1ef857ec200496d8ede8dacab83279fcae5f3daf))

## [0.5.1](https://github.com/yigitlevent/struck-lang/compare/struck-v0.5.0...struck-v0.5.1) (2026-12-14)


### Bug fixes

* build the compiler on Windows ([453539c](https://github.com/yigitlevent/struck-lang/commit/453539cbfd8c48b0f0655cc78350dca751bae45f))
* build the compiler on Windows ([8d4d272](https://github.com/yigitlevent/struck-lang/commit/8d4d272a6bf94f9c421c797c7095277e88aa86bd))

## [0.5.0](https://github.com/yigitlevent/struck-lang/compare/struck-v0.4.0...struck-v0.5.0) (2026-12-14)


### Features

* add Random, the Integer bound, Slice.swap and system entropy ([4d4afa7](https://github.com/yigitlevent/struck-lang/commit/4d4afa7a1bdd18890e26a3b3d991e01e84bb17d9))
* allow a leading `|` before a match arm and format every arm with it ([f33d3e2](https://github.com/yigitlevent/struck-lang/commit/f33d3e2ace0210ebff111c0c84a273bbc1634d9c))
* bit operators on integers ([01881d4](https://github.com/yigitlevent/struck-lang/commit/01881d441a888a89ea21bb186df1c2f7e26951e8))
* compiler-known operations as function values ([13c480f](https://github.com/yigitlevent/struck-lang/commit/13c480fe9a425a50bc305449227016a84cd5ddd1))
* fix the bugs found while writing the learn book ([de0ac1e](https://github.com/yigitlevent/struck-lang/commit/de0ac1e02b177c827eab56508e608d7eaf87fc8f))
* **ownership:** a method call lends only the fields the method uses ([c5cf123](https://github.com/yigitlevent/struck-lang/commit/c5cf123572ed22220bfd72f0cd1227736bb170cb))
* **stl:** Checked&lt;T&gt; for checked arithmetic over several steps ([63ad37d](https://github.com/yigitlevent/struck-lang/commit/63ad37d80a5ca046bbff1d0f5357c673ed69a24d))
* **stl:** Math functions and constants ([00a73a8](https://github.com/yigitlevent/struck-lang/commit/00a73a8712334ace9939ac2efa4c8d7365fbf654))
* **stl:** process arguments, environment and exit ([e66f39f](https://github.com/yigitlevent/struck-lang/commit/e66f39f0e8e2e07426b6843b611e42987eda613f))
* **stl:** Reader and Writer traits with buffered adapters ([c2e9d81](https://github.com/yigitlevent/struck-lang/commit/c2e9d81659e5360f4b4a612b069c913733666c4f))


### Bug fixes

* bind a choice between string literals with a let ([b4a21df](https://github.com/yigitlevent/struck-lang/commit/b4a21dff8efb1eb17735af414140d738e27bd330))
* break a long chain of binary operators in the formatter ([9c5d82a](https://github.com/yigitlevent/struck-lang/commit/9c5d82a659e29242c18894bc41abd0ca641c9c1a))
* check name case in the standard library ([15786ed](https://github.com/yigitlevent/struck-lang/commit/15786edf30a7ca0c14727778ac3e7ed270cf03ca))
* format a method named `from` with a tight `(` ([8caabe5](https://github.com/yigitlevent/struck-lang/commit/8caabe5774940d328e20e666ee0b39e8d9ebcfad))
* lend a temporary String to a str parameter ([10dd7f9](https://github.com/yigitlevent/struck-lang/commit/10dd7f94afdd8d7643e0fd53747252099ed2cdfe))
* let a label outlive a temporary argument ([8328a46](https://github.com/yigitlevent/struck-lang/commit/8328a469978b2e53b20481bd4b6ea43d9ad9e819))
* lower long Array.filled and Vec.from as loops ([890902f](https://github.com/yigitlevent/struck-lang/commit/890902f5605fa15a03ed5b483e51f5b96a158de2))
* make the design pages and the compiler agree ([2e666d7](https://github.com/yigitlevent/struck-lang/commit/2e666d781011c834d87e69c2ac9f576f8bdeccf7))
* point a missing `return` at the value, with a repair ([8390bc2](https://github.com/yigitlevent/struck-lang/commit/8390bc204ac51a56fe133c3a3a2d56a2c00d1045))
* point a missing `return` at the value, with a repair ([b056d14](https://github.com/yigitlevent/struck-lang/commit/b056d149adf9ad900fe0f9f4f2be15d00999a063))
* read a view branch beside a value in match, if and ?: ([240ab98](https://github.com/yigitlevent/struck-lang/commit/240ab98e0b079dbfcdb72a44032ca4c8630af8b3))
* read a view on the right of a compound assignment ([8c2e4a5](https://github.com/yigitlevent/struck-lang/commit/8c2e4a5e828630437bdaa7125fe7805596f44010))
* report a method of a layer left out as M0007 ([a5eaecb](https://github.com/yigitlevent/struck-lang/commit/a5eaecbddda027f27ab98b3e1fc5bf2f28d2288c))
* treat a `str` element of a `Slice<str>` as a `str` ([f33d3e2](https://github.com/yigitlevent/struck-lang/commit/f33d3e2ace0210ebff111c0c84a273bbc1634d9c))
* **typecheck:** lend a generic call's result to a read parameter ([73a6db8](https://github.com/yigitlevent/struck-lang/commit/73a6db890df338e97ecdfecc9628c747f98c237b))

## [0.4.0](https://github.com/yigitlevent/struck-lang/compare/struck-v0.3.0...struck-v0.4.0) (2026-12-12)


### ⚠ BREAKING CHANGES

* such lambdas now move what they capture, so a local used after one of these calls is a use of a moved value.
* programs with `export` in a `.srd`, a static function called on a value, wrong-case names or an adopted ordinary record no longer check; `struck fix` repairs the first three.

### Features

* accept two index borrows the checker proves distinct ([10f4fdf](https://github.com/yigitlevent/struck-lang/commit/10f4fdf28aed3531fcf80cfb6edc06c7c200c2df))
* bind a value or leave the function with let-else ([3a85452](https://github.com/yigitlevent/struck-lang/commit/3a8545289198a123cd4288f22e0b548bf8168b7d))
* closures that leave their scope move their captures ([f35a79e](https://github.com/yigitlevent/struck-lang/commit/f35a79ed4256418e6ac5db26fa415728f786a4ab))
* **lower:** compiler-expanded operations as native function values ([443787b](https://github.com/yigitlevent/struck-lang/commit/443787badf9cba1f0bd54e159ad9c3c2aad258f3))
* make the compiler follow the design pages ([5292ba4](https://github.com/yigitlevent/struck-lang/commit/5292ba4e3cd7547dcc5fc4228f13a2e81020e33d))


### Bug fixes

* an operator calls the impl its right operand picks ([b8439e2](https://github.com/yigitlevent/struck-lang/commit/b8439e2eaa0c91df3b6c5d9b3e8bd73ed4bf0914))
* call a function value held in a record field natively ([34025de](https://github.com/yigitlevent/struck-lang/commit/34025de4549ee56946d1c40c710559e6602891c5))
* **interp:** an index-checked prelude operation called through a function ([443787b](https://github.com/yigitlevent/struck-lang/commit/443787badf9cba1f0bd54e159ad9c3c2aad258f3))
* let a `Fn(str)` meet a `Fn(View<T>)` bound at `T = str` ([ec55b31](https://github.com/yigitlevent/struck-lang/commit/ec55b314f3d42a321f4e5f9dcfeb549675d1220d))
* let a user type hold a closure that holds no view ([c2bbc1a](https://github.com/yigitlevent/struck-lang/commit/c2bbc1a28b37a51728331845410679054363ba01))

## [0.3.0](https://github.com/yigitlevent/struck-lang/compare/struck-v0.2.0...struck-v0.3.0) (2026-12-12)


### Features

* () is the unit value ([00dfc1e](https://github.com/yigitlevent/struck-lang/commit/00dfc1ef9c37aaffc2738c4daa257aca8011344a))
* a later match arm takes the earlier arms' type ([ee2d95d](https://github.com/yigitlevent/struck-lang/commit/ee2d95dd00e334478ee2a311e8743adc354055f8))
* a later match arm takes the earlier arms' type ([c0e0ace](https://github.com/yigitlevent/struck-lang/commit/c0e0acebf144ac6a87ab9bc3e6c5c913d4d84b81))
* add array literals and Vec.from over an array ([f5fb442](https://github.com/yigitlevent/struck-lang/commit/f5fb442c0f23b56aa958192be579a166a73051e0))
* add AtomicPtr&lt;T&gt; ([d07642b](https://github.com/yigitlevent/struck-lang/commit/d07642ba7383820ddc6e3c4b8ef2c852a0791f2c))
* add f16, a 16-bit float for storage ([b4265ff](https://github.com/yigitlevent/struck-lang/commit/b4265ff7d1a148c4bbc46d7d120ee1ff2c556179))
* allow any expression in a part of a string literal ([a0bac29](https://github.com/yigitlevent/struck-lang/commit/a0bac2934448f5f285c4eca1afd36c25c072ae9d))
* array literals, type aliases, f16, assets and expressions in string parts ([02dd46a](https://github.com/yigitlevent/struck-lang/commit/02dd46a9513feecbec65a30c9e4dd3061786b3de))
* build asset files into the program and read them with `Asset.bytes` ([d161723](https://github.com/yigitlevent/struck-lang/commit/d1617232c2fbee4a912171f1e877f6d3f9553037))
* byte literals ([3df35ea](https://github.com/yigitlevent/struck-lang/commit/3df35ea3d1fe648a9d248b7a260d403fc2224264))
* full semantic model for agents ([a5df3de](https://github.com/yigitlevent/struck-lang/commit/a5df3de302acc444e90a1a363a06d044f2047bcb))
* read a union of string literals from text ([97c1712](https://github.com/yigitlevent/struck-lang/commit/97c1712d662942318ad566d30aa71d733bae1777))
* round a float into an integer with floor, ceil, round and trunc ([7dee4ca](https://github.com/yigitlevent/struck-lang/commit/7dee4ca6b9c12966ef2e9199fe235c3886cdd4ea))
* struck fix writes a stub for a when section's missing method ([73fe190](https://github.com/yigitlevent/struck-lang/commit/73fe1906bee718c1a0b80dac3160919acb84dfa6))
* type aliases ([e1a6212](https://github.com/yigitlevent/struck-lang/commit/e1a6212105095f1075e27163fad44a5afe7530c1))


### Bug fixes

* a return inside an unsafe block ends the function ([5826a5c](https://github.com/yigitlevent/struck-lang/commit/5826a5c693276cd5700aa62d55e6139be53fd656))
* copy a Copy value in a let from a mut parameter ([7b3603c](https://github.com/yigitlevent/struck-lang/commit/7b3603cff83dc5dad75591fec87bb6db1d489a87))
* float cmp gives one total order in both backends ([13fea72](https://github.com/yigitlevent/struck-lang/commit/13fea72aa76f291cf3cf071417c8c63766c1a15e))
* name a foreign parameter as the program writes it in messages ([2094f77](https://github.com/yigitlevent/struck-lang/commit/2094f774d416a28d77b85e6ea374129da0675ea2))
* print the shortest float text natively when the nearest digits miss ([ae327d4](https://github.com/yigitlevent/struck-lang/commit/ae327d47166306a86f17e81795927e43cb77ea2d))
* report one error for a string literal closed on the next line ([a556a0c](https://github.com/yigitlevent/struck-lang/commit/a556a0c11c467e423d34dd7f9786ab1a56a3500c))

## [0.2.0](https://github.com/yigitlevent/struck-lang/compare/struck-v0.1.0...struck-v0.2.0) (2026-12-12)


### ⚠ BREAKING CHANGES

* `ViewMut<Slice<T>>` no longer checks; run `struck fix` to rewrite it as `SliceMut<T>`.

### Features

* add `IoError` and fixed inputs for interpreted and native runs ([e25ce37](https://github.com/yigitlevent/struck-lang/commit/e25ce3743bf96f9f353f15976ca373176da85994))
* add a sealed `Float` trait that only f32 and f64 satisfy ([2da3a1c](https://github.com/yigitlevent/struck-lang/commit/2da3a1c72bf25976451936604f855adaa8504769))
* add hex, Base64 and Base32 encodings and integer byte order ([1ad7f26](https://github.com/yigitlevent/struck-lang/commit/1ad7f26fe6bd8f5eaf466e7d67f93da9fa1ae508))
* add raw pointers, Pointer&lt;T&gt; and PointerMut&lt;T&gt; ([87d6c9e](https://github.com/yigitlevent/struck-lang/commit/87d6c9e6b15959c9accaf7a231f1db8529c18a52))
* add tryFold, tryForEach and forEach, and make (a..b) a sequence ([004e53a](https://github.com/yigitlevent/struck-lang/commit/004e53ab0f8b45cb4de85f5a674122f057121b17))
* add workspace symbol search and go to implementation ([6df3570](https://github.com/yigitlevent/struck-lang/commit/6df35701ed74dfd2fb1342c2d2e5284d48e40f91))
* allow `match ($)` as a pipeline stage ([371ce8f](https://github.com/yigitlevent/struck-lang/commit/371ce8ff49c83858d19ca7e2860739d75eb97146))
* allow `Self` at the head of a path in impls and trait default bodies ([c7d5d88](https://github.com/yigitlevent/struck-lang/commit/c7d5d886a2c0761a65863dccb7751cbe946287fb))
* cheap variants, or-patterns, match guards and `is` expressions ([797779a](https://github.com/yigitlevent/struck-lang/commit/797779a6a6dfc9b776f75eaa87b5266e50f75332))
* color names by what the compiler resolved them to ([b9b5307](https://github.com/yigitlevent/struck-lang/commit/b9b53077fadaa8efc2532a0e25ba19d38db2b3a4))
* derive Clone, Eq, Ord and Show from a type's parts ([722b156](https://github.com/yigitlevent/struck-lang/commit/722b15675b0fe7e00f8e5935ad2486c5ab0663d1))
* inlay hints for inferred types and pipeline fusion ([eb9b9aa](https://github.com/yigitlevent/struck-lang/commit/eb9b9aa1f480c5f23a13c0d8413becf3f659b673))
* keep a table's rows sorted by declared key columns ([bd8a96c](https://github.com/yigitlevent/struck-lang/commit/bd8a96cfc7d84f211dbeca01bec1d6135ca0e111))
* lambda expression bodies, field shorthand and the `|> try` stage ([19595c8](https://github.com/yigitlevent/struck-lang/commit/19595c8b83a69ea00bf4a75a458d6a14bd493903))
* name a writable slice `SliceMut<T>` ([5f86d01](https://github.com/yigitlevent/struck-lang/commit/5f86d01f3325c01dead0caa541c3998f3fb19b3f))
* nominal types ([e4624e0](https://github.com/yigitlevent/struck-lang/commit/e4624e091304b74c2c424c5fac3a39de61075740))
* pass tables, row views and handles to C ([89bf2ac](https://github.com/yigitlevent/struck-lang/commit/89bf2acd9fcf779706bd4597b7e8c4ac17f92421))
* pipeline-directed names ([5fd1a98](https://github.com/yigitlevent/struck-lang/commit/5fd1a98352cdcb1356b53060a207005e09cd8924))
* warn on a when section's restated signatures and body types ([2c9d19d](https://github.com/yigitlevent/struck-lang/commit/2c9d19df20468eb70aa147c833dae3e4e41b7c0d))


### Bug fixes

* clear the Clippy errors that fail CI ([33b5130](https://github.com/yigitlevent/struck-lang/commit/33b5130d99d19faf8d3d52ded557dd2d5ff84044))
* report a project type with a prelude name as R0017 alone ([a7c4ae5](https://github.com/yigitlevent/struck-lang/commit/a7c4ae5a3630bc11c4b2e692d2cb353c0125aecd))


### Performance

* link only the runtime functions a program calls ([d6f876d](https://github.com/yigitlevent/struck-lang/commit/d6f876d0b8d8cd7d3e486c7986b27df8742ea90f))
* load only the standard-library layers a project enables ([6c92119](https://github.com/yigitlevent/struck-lang/commit/6c9211956138cb61d3330f051b30a31691b013b1))

## Changelog
