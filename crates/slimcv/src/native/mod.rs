//! The module's work done here, in Rust, with nothing of the module's code
//! run: each piece written from reading what the module does and checked
//! against the module itself, value for value (`examples/native_check.rs`
//! for the pieces, `examples/native_run.rs` for whole runs, with reference
//! data dumped from the running module by `scripts/slimcv`).
//!
//! Every sum is made in the order the module's own code makes it, so a
//! frame and its mask come out the module's to the byte. [`track`] is the
//! whole of it for a frame, and follows the caller from one to the next;
//! [`convert`] takes a frame to its two planes and back; [`pre`] makes the
//! network's input; [`net`] has the kernels and [`model`] reads the two
//! networks out of the module's file; [`post`] cleans the mask at the
//! working size; [`refine`] brings it to the frame's along the picture's
//! edges; [`blur`] blurs the room or lays a picture in.

pub mod blur;
pub mod convert;
pub mod model;
pub mod net;
pub mod post;
pub mod pre;
pub mod refine;
pub mod track;
