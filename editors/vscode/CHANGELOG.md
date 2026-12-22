# Changelog

## [0.4.0](https://github.com/yigitlevent/struck-lang/compare/vscode-v0.3.0...vscode-v0.4.0) (2026-12-22)


### ⚠ BREAKING CHANGES

* releases have no Intel macOS (x86_64-apple-darwin) archive. Building from source needs a released `struck` (or any struck that builds compiler/) instead of a Rust toolchain.
* `c ? a : b` no longer parses; write `if (c) { a } else { b }`.

### Features

* accept a release such as `0.6.0` in a manifest's `struck` field ([ba6186d](https://github.com/yigitlevent/struck-lang/commit/ba6186da780526304f1bc307077fc7d5770e2db1))
* add fixed decimals, padding and part formats in string literals ([efe88a6](https://github.com/yigitlevent/struck-lang/commit/efe88a6ae03fe83999c3822310f0f5699064a32e))
* add the net layer with IpAddress, SocketAddress and Net.lookup ([bbfc72e](https://github.com/yigitlevent/struck-lang/commit/bbfc72e7633feb56831cd1fa3329725f5c7b6ad8))
* add the package manager ([d8439df](https://github.com/yigitlevent/struck-lang/commit/d8439df01bb26a7a286561ca6273f95f78432f90))
* add type descriptors and field loops ([dd4f19a](https://github.com/yigitlevent/struck-lang/commit/dd4f19a45f66a8b659552d865e0559e2d354303d))
* build and run programs for ARM64 Linux ([db46049](https://github.com/yigitlevent/struck-lang/commit/db46049fcc883b73e950475605b9c56e3fee053e))
* build for macOS and Windows ([dd745fd](https://github.com/yigitlevent/struck-lang/commit/dd745fd4b9e405056bd4d525ef4654fd78681728))
* build, test and release struck without Rust ([b475ef4](https://github.com/yigitlevent/struck-lang/commit/b475ef4b74ba290aa9e1efa2a52432d58fcbb401))
* child processes, a release in `struck`, and union-method fixes ([a1a5fa7](https://github.com/yigitlevent/struck-lang/commit/a1a5fa7d3fa22df46a454dee9c3a7ffa4816c74a))
* else if chains replace the ?: conditional ([facb957](https://github.com/yigitlevent/struck-lang/commit/facb957c775284a10c1a070c05ea39e6ad34cf25))
* let a package link C code through its manifest ([05ea380](https://github.com/yigitlevent/struck-lang/commit/05ea380ea921073cf693a02ef41747292a74847e))
* read and write JSON ([40a5577](https://github.com/yigitlevent/struck-lang/commit/40a55779888d634b6468f05c31ff706c8fbd029f))
* run every test with the Struck compiler; faster check, editor and builds ([92a3fb1](https://github.com/yigitlevent/struck-lang/commit/92a3fb17e618b817ef9d8ae087d9fdec60cc58d5))
* run the project again on each save with struck run --interpreted --watch ([22abc5d](https://github.com/yigitlevent/struck-lang/commit/22abc5defaf37c7a1c55c7cd8bc8c37b3f1c1d8f))


### Bug fixes

* a union that holds itself through a `Vec` of records now builds ([40a5577](https://github.com/yigitlevent/struck-lang/commit/40a55779888d634b6468f05c31ff706c8fbd029f))
* str methods on a parameter given a String run in the interpreter ([bbfc72e](https://github.com/yigitlevent/struck-lang/commit/bbfc72e7633feb56831cd1fa3329725f5c7b6ad8))
* the native backend compares arrays element by element ([bbfc72e](https://github.com/yigitlevent/struck-lang/commit/bbfc72e7633feb56831cd1fa3329725f5c7b6ad8))

## [0.3.0](https://github.com/yigitlevent/struck-lang/compare/vscode-v0.2.0...vscode-v0.3.0) (2026-12-14)


### Features

* bit operators on integers ([01881d4](https://github.com/yigitlevent/struck-lang/commit/01881d441a888a89ea21bb186df1c2f7e26951e8))
* fix the bugs found while writing the learn book ([de0ac1e](https://github.com/yigitlevent/struck-lang/commit/de0ac1e02b177c827eab56508e608d7eaf87fc8f))

## [0.2.0](https://github.com/yigitlevent/struck-lang/compare/vscode-v0.1.0...vscode-v0.2.0) (2026-12-12)


### Features

* () is the unit value ([00dfc1e](https://github.com/yigitlevent/struck-lang/commit/00dfc1ef9c37aaffc2738c4daa257aca8011344a))
* add f16, a 16-bit float for storage ([b4265ff](https://github.com/yigitlevent/struck-lang/commit/b4265ff7d1a148c4bbc46d7d120ee1ff2c556179))
* allow any expression in a part of a string literal ([a0bac29](https://github.com/yigitlevent/struck-lang/commit/a0bac2934448f5f285c4eca1afd36c25c072ae9d))
* array literals, type aliases, f16, assets and expressions in string parts ([02dd46a](https://github.com/yigitlevent/struck-lang/commit/02dd46a9513feecbec65a30c9e4dd3061786b3de))
* build asset files into the program and read them with `Asset.bytes` ([d161723](https://github.com/yigitlevent/struck-lang/commit/d1617232c2fbee4a912171f1e877f6d3f9553037))
* byte literals ([3df35ea](https://github.com/yigitlevent/struck-lang/commit/3df35ea3d1fe648a9d248b7a260d403fc2224264))

## [0.1.0](https://github.com/yigitlevent/struck-lang/compare/vscode-v0.0.4...vscode-v0.1.0) (2026-12-12)


### ⚠ BREAKING CHANGES

* **deps:** the extension needs VS Code 1.150 or newer.

### Features

* add workspace symbol search and go to implementation ([6df3570](https://github.com/yigitlevent/struck-lang/commit/6df35701ed74dfd2fb1342c2d2e5284d48e40f91))
* cheap variants, or-patterns, match guards and `is` expressions ([797779a](https://github.com/yigitlevent/struck-lang/commit/797779a6a6dfc9b776f75eaa87b5266e50f75332))
* color names by what the compiler resolved them to ([b9b5307](https://github.com/yigitlevent/struck-lang/commit/b9b53077fadaa8efc2532a0e25ba19d38db2b3a4))
* inlay hints for inferred types and pipeline fusion ([eb9b9aa](https://github.com/yigitlevent/struck-lang/commit/eb9b9aa1f480c5f23a13c0d8413becf3f659b673))


### Chores

* **deps:** raise the minimum VS Code to 1.150 and move the extension to languageclient 12, TypeScript 7 and esbuild 0.28 ([873a289](https://github.com/yigitlevent/struck-lang/commit/873a2894ade601ed8b1d2463b903338cf40f5834))

## Changelog
