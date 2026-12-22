# Changelog

## [1.1.0](https://github.com/yigitlevent/struck-lang/compare/ui-v1.0.0...ui-v1.1.0) (2026-12-22)


### Features

* add the ui package ([86d6ce0](https://github.com/yigitlevent/struck-lang/commit/86d6ce031095ac9517d57577fc7e48f62d16289d))
* terminal package, ui widgets, borrow fixes and parallel CI ([ac71549](https://github.com/yigitlevent/struck-lang/commit/ac71549e1fb3f041f1184f2b73c272a89f4879a5))
* **ui:** add a canvas of dots, lines and blocks ([91b076e](https://github.com/yigitlevent/struck-lang/commit/91b076e42de8bcc4e42d5861328338a25a67b160))
* **ui:** add borders and titles ([23e689e](https://github.com/yigitlevent/struck-lang/commit/23e689e7a24c62d204bf2fd57a43ea2a4e0fa7f7))
* **ui:** add buttons, checkboxes, radios, tabs, lists, tables and progress ([bb24c52](https://github.com/yigitlevent/struck-lang/commit/bb24c527804ab94e916e92f2f846a444343eb928))
* **ui:** add styles, tones and themes ([c10915e](https://github.com/yigitlevent/struck-lang/commit/c10915ed6238f8cd4de2d45decd8891476390c7a))
* **ui:** add subscriptions to intervals and resizes ([30cc6fe](https://github.com/yigitlevent/struck-lang/commit/30cc6feeccc99912085aad96fa78286fa7df6ac5))
* **ui:** add text fields, selects and dialogs ([37fc500](https://github.com/yigitlevent/struck-lang/commit/37fc5006d923ea1625d56922c55a0935ff830894))
* **ui:** add the element tree, its layout and a program's functions ([861f79e](https://github.com/yigitlevent/struck-lang/commit/861f79ea373045c3acd5d329c061ca9c02dff834))
* **ui:** add the test driver and pinned snapshots ([8e5f298](https://github.com/yigitlevent/struck-lang/commit/8e5f298f804be737d5de07b450b1faf3e143353c))
* **ui:** add timer, file, HTTP, clipboard, storage and quit actions ([198287f](https://github.com/yigitlevent/struck-lang/commit/198287fdd164b536261e964083c248e482905a52))
* **ui:** diff two element trees into patches ([e77ee7f](https://github.com/yigitlevent/struck-lang/commit/e77ee7f18342624a90bbaa2b76e403d599aca745))
* **ui:** draw a scrollbar and scroll with it ([818a578](https://github.com/yigitlevent/struck-lang/commit/818a578f39ae4e4ac9450cb0f12cc7a3c4846b19))
* **ui:** give a backend an accessibility tree ([749dbb9](https://github.com/yigitlevent/struck-lang/commit/749dbb96c7412f1c53c360506463574a93c5aeea))
* **ui:** handle the pointer ([7318748](https://github.com/yigitlevent/struck-lang/commit/73187489dc458f2d1f3860ce7f2213670abc165c))
* **ui:** lay out the element tree ([7ebac86](https://github.com/yigitlevent/struck-lang/commit/7ebac86018114ee7e9d581ac8f5739addb856985))
* **ui:** move the focus with Tab and click with Enter and Space ([b0e6da2](https://github.com/yigitlevent/struck-lang/commit/b0e6da28aec9c0aac28ee8c052b6f44c29662bab))
* **ui:** take keys, text, pastes, focus and resizes ([d72ce78](https://github.com/yigitlevent/struck-lang/commit/d72ce78fab9cbaabdcf4e1c03e27708084601e3a))


### Bug fixes

* call a Box&lt;dyn Fn&gt; through a view ([88f19a0](https://github.com/yigitlevent/struck-lang/commit/88f19a052243e4f593668c9a76857e4a33e13d40)), refs [#113](https://github.com/yigitlevent/struck-lang/issues/113)
* make a dyn Fn of a type parameter the one written with its Copy type ([0f014e3](https://github.com/yigitlevent/struck-lang/commit/0f014e30f32f47fee582b1c1268aa51b4d34061c)), refs [#116](https://github.com/yigitlevent/struck-lang/issues/116)
* read a Copy parameter of a dyn Fn in a field by value ([392ca52](https://github.com/yigitlevent/struck-lang/commit/392ca5228ffa74efee52856a8d2a9682cfbdd2e7)), refs [#114](https://github.com/yigitlevent/struck-lang/issues/114)

## 1.0.0 (2026-12-22)


### Features

* add the ui package ([86d6ce0](https://github.com/yigitlevent/struck-lang/commit/86d6ce031095ac9517d57577fc7e48f62d16289d))
* **ui:** add subscriptions to intervals and resizes ([30cc6fe](https://github.com/yigitlevent/struck-lang/commit/30cc6feeccc99912085aad96fa78286fa7df6ac5))
* **ui:** add the element tree, its layout and a program's functions ([861f79e](https://github.com/yigitlevent/struck-lang/commit/861f79ea373045c3acd5d329c061ca9c02dff834))
* **ui:** add the test driver and pinned snapshots ([8e5f298](https://github.com/yigitlevent/struck-lang/commit/8e5f298f804be737d5de07b450b1faf3e143353c))
* **ui:** add timer, file, HTTP, clipboard, storage and quit actions ([198287f](https://github.com/yigitlevent/struck-lang/commit/198287fdd164b536261e964083c248e482905a52))
* **ui:** diff two element trees into patches ([e77ee7f](https://github.com/yigitlevent/struck-lang/commit/e77ee7f18342624a90bbaa2b76e403d599aca745))
* **ui:** handle the pointer ([7318748](https://github.com/yigitlevent/struck-lang/commit/73187489dc458f2d1f3860ce7f2213670abc165c))
* **ui:** lay out the element tree ([7ebac86](https://github.com/yigitlevent/struck-lang/commit/7ebac86018114ee7e9d581ac8f5739addb856985))
* **ui:** take keys, text, pastes, focus and resizes ([d72ce78](https://github.com/yigitlevent/struck-lang/commit/d72ce78fab9cbaabdcf4e1c03e27708084601e3a))


### Bug fixes

* call a Box&lt;dyn Fn&gt; through a view ([88f19a0](https://github.com/yigitlevent/struck-lang/commit/88f19a052243e4f593668c9a76857e4a33e13d40)), refs [#113](https://github.com/yigitlevent/struck-lang/issues/113)
