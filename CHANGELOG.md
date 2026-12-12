# Changelog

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
