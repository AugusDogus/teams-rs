//! The WebKitGTK functions the sign-in window calls, looked up as it opens.
//! Linked, they had every launch load WebKit, GTK and what those need: 141
//! of the process's 155 libraries, 18 MiB and most of the time before
//! `main`, for a window shown once in months.

use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};

use anyhow::{Context as _, Result};
use libloading::os::unix::{Library, RTLD_GLOBAL, RTLD_LAZY};

/// GTK's, GLib's and WebKit's are found through it, since it needs them.
const LIBRARY: &str = "libwebkit2gtk-4.1.so.0";

/// A `GObject` of any class, owned by whoever its function's C
/// documentation says.
pub type Object = *mut c_void;

macro_rules! functions {
    ($($name:ident: $signature:ty,)*) => {
        /// Each as WebKitGTK 4.1's, GTK 3's and GLib 2's headers declare it.
        pub struct Webkit { $(pub $name: $signature,)* }

        impl Webkit {
            /// Load the libraries, which stay for the life of the process
            /// (GTK can't be unloaded).
            pub fn load() -> Result<Webkit> {
                // SAFETY: the system's own library, whose initializers are
                // those that ran at every start while it was linked.
                let library = unsafe { Library::open(Some(LIBRARY), RTLD_LAZY | RTLD_GLOBAL) }.with_context(|| {
                    format!("signing in needs WebKitGTK, and {LIBRARY} couldn't be loaded. Install it (webkit2gtk-4.1 on Arch, libwebkit2gtk-4.1-0 on Debian and Ubuntu, webkit2gtk4.1 on Fedora), then start Teams again. Nothing was changed")
                })?;
                let library = std::mem::ManuallyDrop::new(library);
                Ok(Webkit {
                    // SAFETY: the signature is the one its header declares.
                    $($name: *unsafe { library.get::<$signature>(concat!(stringify!($name), "\0").as_bytes()) }
                        .with_context(|| format!("{LIBRARY} has no {}", stringify!($name)))?,)*
                })
            }
        }
    };
}

functions! {
    gtk_init_check: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char) -> c_int,
    gtk_main: unsafe extern "C" fn(),
    gtk_main_quit: unsafe extern "C" fn(),
    gtk_events_pending: unsafe extern "C" fn() -> c_int,
    gtk_main_iteration_do: unsafe extern "C" fn(c_int) -> c_int,
    gtk_window_new: unsafe extern "C" fn(c_int) -> Object,
    gtk_window_set_title: unsafe extern "C" fn(Object, *const c_char),
    gtk_window_set_default_size: unsafe extern "C" fn(Object, c_int, c_int),
    gtk_container_add: unsafe extern "C" fn(Object, Object),
    gtk_widget_show_all: unsafe extern "C" fn(Object),
    gtk_widget_hide: unsafe extern "C" fn(Object),
    gtk_widget_destroy: unsafe extern "C" fn(Object),
    g_object_unref: unsafe extern "C" fn(Object),
    g_signal_connect_data: unsafe extern "C" fn(Object, *const c_char, OnDelete, *const c_void, *const c_void, c_uint) -> c_ulong,
    g_timeout_add: unsafe extern "C" fn(c_uint, OnTick, *mut c_void) -> c_uint,
    g_source_remove: unsafe extern "C" fn(c_uint) -> c_int,
    webkit_website_data_manager_new: unsafe extern "C" fn(*const c_char, ...) -> Object,
    webkit_website_data_manager_get_cookie_manager: unsafe extern "C" fn(Object) -> Object,
    webkit_cookie_manager_set_persistent_storage: unsafe extern "C" fn(Object, *const c_char, c_int),
    webkit_web_context_new_with_website_data_manager: unsafe extern "C" fn(Object) -> Object,
    webkit_web_view_new_with_context: unsafe extern "C" fn(Object) -> Object,
    webkit_web_view_get_uri: unsafe extern "C" fn(Object) -> *const c_char,
    webkit_web_view_load_uri: unsafe extern "C" fn(Object, *const c_char),
}

/// A window's `delete-event`: the window, the event, the data connected.
/// Nonzero keeps the window.
pub type OnDelete = unsafe extern "C" fn(Object, *mut c_void, *const c_void) -> c_int;
/// A timeout's tick, with its data. Zero ends it.
pub type OnTick = unsafe extern "C" fn(*mut c_void) -> c_int;

/// `GTK_WINDOW_TOPLEVEL`.
pub const TOPLEVEL: c_int = 0;
/// `WEBKIT_COOKIE_PERSISTENT_STORAGE_TEXT`.
pub const COOKIES_AS_TEXT: c_int = 0;

#[cfg(test)]
mod tests {
    #[test]
    fn every_function_the_sign_in_window_calls_is_there() {
        super::Webkit::load().map(|_| ()).unwrap_or_else(|e| panic!("{e:#}"));
    }
}
