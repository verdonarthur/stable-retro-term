# Changelog

## [0.4.0](https://github.com/verdonarthur/stable-retro-term/compare/v0.3.2...v0.4.0) (2026-12-30)


### Features

* **app:** add an app icon and match the window to it ([#60](https://github.com/verdonarthur/stable-retro-term/issues/60)) ([ac489ac](https://github.com/verdonarthur/stable-retro-term/commit/ac489ac6ef55d4f49e828b5baea4e22f1890c5e3))
* **app:** make the menus, Quick Settings, and splits easier to use ([#65](https://github.com/verdonarthur/stable-retro-term/issues/65)) ([523f010](https://github.com/verdonarthur/stable-retro-term/commit/523f010bb91aedfe9629f56a21437a97dc69fa38))
* **app:** separate profiles from themes and save with one key ([#66](https://github.com/verdonarthur/stable-retro-term/issues/66)) ([6b1a5e7](https://github.com/verdonarthur/stable-retro-term/commit/6b1a5e7a30eb449624eeb46b7cb1599320bb09aa))
* **effects:** add depth to the CRT effects and film-inspired presets ([#59](https://github.com/verdonarthur/stable-retro-term/issues/59)) ([e23a3cf](https://github.com/verdonarthur/stable-retro-term/commit/e23a3cfd8a38fd55eddd61fc6dba6121379c271e))
* **terminal:** show inline images with a kitty graphics subset ([#61](https://github.com/verdonarthur/stable-retro-term/issues/61)) ([7f79174](https://github.com/verdonarthur/stable-retro-term/commit/7f79174652d99e5991f1a644e6cb4805653953cb))

## [0.3.2](https://github.com/verdonarthur/stable-retro-term/compare/v0.3.1...v0.3.2) (2026-12-10)


### Bug Fixes

* **release:** sync Cargo.lock on release PRs and override the gate without a GPU runner ([#53](https://github.com/verdonarthur/stable-retro-term/issues/53)) ([f2f54f3](https://github.com/verdonarthur/stable-retro-term/commit/f2f54f3076e4c9e7fa1f7a2f0032938f4e22dd79))

## [0.3.1](https://github.com/verdonarthur/stable-retro-term/compare/v0.3.0...v0.3.1) (2026-12-09)


### Bug Fixes

* **test:** keep sleep a separate job under bash 5.2 ([#49](https://github.com/verdonarthur/stable-retro-term/issues/49)) ([b04555b](https://github.com/verdonarthur/stable-retro-term/commit/b04555b361e19fac823eb4581b8edcde2e01b73c))

## [0.3.0](https://github.com/verdonarthur/stable-retro-term/compare/v0.2.0...v0.3.0) (2026-12-09)


### Features

* **app:** save and switch appearance profiles ([#34](https://github.com/verdonarthur/stable-retro-term/issues/34)) ([b416bf4](https://github.com/verdonarthur/stable-retro-term/commit/b416bf4d195c72af63a393b48407113679cc2a2c))
* **fonts:** bundle retro fonts and add native pixel rasterization ([#33](https://github.com/verdonarthur/stable-retro-term/issues/33)) ([b742f9f](https://github.com/verdonarthur/stable-retro-term/commit/b742f9f482344b0224bfafe90547ea2eb9d02a84))
* **input:** report mouse events to terminal programs ([#48](https://github.com/verdonarthur/stable-retro-term/issues/48)) ([f5cb36d](https://github.com/verdonarthur/stable-retro-term/commit/f5cb36d8730dc131158aaffff654302bbde49f1b))
* **tabs:** configurable tab bar, vertical tabs, labels, and running-command marker ([#32](https://github.com/verdonarthur/stable-retro-term/issues/32)) ([a8651fa](https://github.com/verdonarthur/stable-retro-term/commit/a8651fa74dbc5742a453ec0b3374524426256ebd))


### Bug Fixes

* **settings:** show the active profile file path ([#35](https://github.com/verdonarthur/stable-retro-term/issues/35)) ([231f0b6](https://github.com/verdonarthur/stable-retro-term/commit/231f0b6d79ad31fae53d84c549087f9f565727ec))
* **terminal:** handle Herdr startup palette queries ([#31](https://github.com/verdonarthur/stable-retro-term/issues/31)) ([d1d602f](https://github.com/verdonarthur/stable-retro-term/commit/d1d602f95156975074ed619ab49b585b243e37d6))


### Performance

* apply easy architecture and performance fixes ([d2614dd](https://github.com/verdonarthur/stable-retro-term/commit/d2614dd1b9e87875a9c680a0bf7bff4301dc9451))

## [0.2.0](https://github.com/verdonarthur/stable-retro-term/compare/v0.1.0...v0.2.0) (2026-12-02)


### ⚠ BREAKING CHANGES

* **config:** the old font keys and config folder are no longer read.


### Features

* **config:** use Alacritty font and color keys ([cd7bed6](https://github.com/verdonarthur/stable-retro-term/commit/cd7bed62fae75f722505b8a996ceb6067425cd8b))
* **release:** Publish an x86_64 AppImage ([bcdc0c1](https://github.com/verdonarthur/stable-retro-term/commit/bcdc0c14b29448eb33cfd7754e6c635ba557444f))


### Bug Fixes

* **app:** Make Quick Settings scrolling visible ([3263130](https://github.com/verdonarthur/stable-retro-term/commit/32631300ace8426adf3bb692d03c6c959a4bfa4e))


### Performance

* **app:** coalesce Quick Settings previews on redraw ([59b1250](https://github.com/verdonarthur/stable-retro-term/commit/59b1250508038cc33a7142f4939729f38fa0f8c4))
* **app:** Stage hidden pane resizes after font changes ([cb6b684](https://github.com/verdonarthur/stable-retro-term/commit/cb6b684496e00091033ad89b9bdea12f36b2ff5f))
* **renderer:** Cache CRT resources across mode switches ([#23](https://github.com/verdonarthur/stable-retro-term/issues/23)) ([01ab489](https://github.com/verdonarthur/stable-retro-term/commit/01ab48921b2c4a0ebf11aabc53859cbaccae7900))
* streamline quick settings rendering and config I/O ([#22](https://github.com/verdonarthur/stable-retro-term/issues/22)) ([92e72c4](https://github.com/verdonarthur/stable-retro-term/commit/92e72c46fbf829c0df06dadc3acccd13a8fc3978))

## [0.1.0](https://github.com/verdonarthur/stable-retro-term/releases/tag/v0.1.0) (2026-11-26)


### Features

* **app:** add a plain Wayland terminal ([528b036](https://github.com/verdonarthur/stable-retro-term/commit/528b03604057d993b3b8496e37a22f4b19888afe))
* **app:** add native tabs and splits ([a03bd1b](https://github.com/verdonarthur/stable-retro-term/commit/a03bd1bdb79bd741aec8a0e119d364fd5292dba6))
* **app:** add settings panel and user documentation ([50b158a](https://github.com/verdonarthur/stable-retro-term/commit/50b158a47b732a801a84bc3b2c8448f0c49f6192))
* **app:** add text configuration and reload ([3c715db](https://github.com/verdonarthur/stable-retro-term/commit/3c715db3fab7c5a927536ffcbd7e61fda6ac51b8))
* **app:** show a banner when a split is refused ([0cbedf9](https://github.com/verdonarthur/stable-retro-term/commit/0cbedf9361ebaf921ea6d17ffa04c4733dbfdac9))
* **perf:** add the Alacritty performance baseline harness ([25b2528](https://github.com/verdonarthur/stable-retro-term/commit/25b2528442b24eb8c8f2025fb058414cee37b609))
* **release:** add packaging and release pipeline ([2210858](https://github.com/verdonarthur/stable-retro-term/commit/2210858533cc3b9f577a403d56c40e4bbc740034))
* **renderer:** add default static CRT effects ([41200c3](https://github.com/verdonarthur/stable-retro-term/commit/41200c3cca804010356bb1941115cddd61f3634e))
* **renderer:** add optional CRT flicker animation ([6bc7d1d](https://github.com/verdonarthur/stable-retro-term/commit/6bc7d1db0532fc66d03f0271f04c1c428027ed89))
* **terminal:** Add Linux PTY sessions ([5f28328](https://github.com/verdonarthur/stable-retro-term/commit/5f2832848f6382b0c1b74acb03dc882c394b8c60))
* **xtask:** Add doctor, check, worktree commands and CI ([0992f7d](https://github.com/verdonarthur/stable-retro-term/commit/0992f7d74e4d898cc799341bf7f5f8fdcaf7c732))


### Bug Fixes

* **ci:** Install actionlint from its GitHub release ([431f892](https://github.com/verdonarthur/stable-retro-term/commit/431f89296a165179475c82d7866a4456785b562f))
* Force no co-authoring for agents ([9b62f2c](https://github.com/verdonarthur/stable-retro-term/commit/9b62f2c58760c6f40f87581e0d5a1d9ff7fc0790))
* **release:** include app features in first release ([1cc988b](https://github.com/verdonarthur/stable-retro-term/commit/1cc988b9ab2f6adfd62874f6498bfb4decae4eda))

## Changelog
