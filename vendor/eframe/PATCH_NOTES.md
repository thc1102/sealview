# SealView eframe patch

This directory is a copy of `eframe` 0.31.1 from crates.io, modified for
SealView.

The only source change is in `src/native/glow_integration.rs`: on Linux the
GL config prefers EGL (`ApiPreference::PreferEgl`) instead of using GLX first
(`ApiPreference::FallbackEgl`).

Reason: on older Mesa releases (Mesa 18.3 on Debian 10/UOS), GLX context
activation fails with `GlxBadContextTag` (reported by X11 as
`GLXBadContextTag`), while EGL works on the same machine. Setting
`SEALVIEW_USE_GLX=1` restores the upstream order for diagnostics.

License: MIT OR Apache-2.0, see `LICENSE-MIT` and `LICENSE-APACHE` in this
directory.
