# Contributing to Obs Lite

Thanks for helping. Obs Lite is maintained by one person on a best-effort basis, so answers can
take a few days.

## Reporting a bug

Open an issue with the *Bug report* form. The version, the system, how it was installed and the
steps that make it happen save a lot of back-and-forth. Security problems go privately through
[SECURITY.md](SECURITY.md), never in a public issue.

## Proposing a feature

Obs Lite's purpose is to record the screen with as little CPU, memory and disk as possible, so
some features are declined on purpose: streaming, scenes, AV1 and H.265, a virtual camera,
multistreaming and on-screen overlays. For anything bigger than a small fix, open an issue first
and describe the problem it solves, so no work is lost on a pull request that cannot be merged.

## Pull requests

- One topic per pull request, with a description of what changes, why, how you tested it and
  what you could not test (for example the other operating system).
- Build and test as described in the README's [Development](README.md#development) section, and
  run before pushing:

  ```sh
  cargo test --locked
  cargo clippy --locked --all-targets -- -D warnings
  ```

  CI runs the same on Windows and Linux, with Rust 1.95 and stable, plus `cargo deny`, the MSI
  and the Flatpak. It also runs them on macOS, in separate jobs that do not block a pull
  request: macOS support is experimental and maintained by its own contributor (see the
  README's macOS section).
- New behaviour comes with a test where it can be tested without a screen or a device, and every
  test is listed in [docs/TESTING.md](docs/TESTING.md) with what it checks. Changes that only a
  person can check (capture, encoding, the interface) say in the pull request what was tried by
  hand.
- Changes on the recording path say what they cost: CPU and memory while recording, and the size
  of `obs-lite.exe`, measured before and after.
- Every text in the interface goes through `tr!` in Spanish and English, and needs its
  translation in each table in `src/i18n/`; a test checks that none is missing.
- User-visible changes get a line under `[Unreleased]` in [CHANGELOG.md](CHANGELOG.md).
- The code is not formatted with rustfmt: please do not reformat code you do not change.
- New dependencies need a good reason, as they add to the size and to what has to be trusted;
  their licenses must be accepted by `deny.toml`.

Code written with an AI assistant is welcome on the same terms (most of Obs Lite was): you have
read it, built it and tested it, and you say so in the pull request.

By contributing you agree that your contribution is licensed under the [MIT license](LICENSE).
