//! The browser is loaded as a shared library by the `Activity` in `MainActivity.kt`. Its
//! `WinitView` calls the entry point that the `browser` library exports, so this `main` is
//! never called.

use blitz_browser as _;

fn main() {}
