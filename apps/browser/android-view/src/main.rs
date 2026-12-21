//! The browser is loaded as a shared library by the `Activity` in `MainActivity.kt`, and started
//! from the `JNI_OnLoad` it exports, so this `main` is never called.

use blitz_browser as _;

fn main() {}
