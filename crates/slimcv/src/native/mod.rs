//! The module's work done here, in Rust, with nothing of the module's code
//! run: each piece written from reading what the module does and checked
//! against the module itself, value for value (`examples/native_check.rs`
//! with reference data dumped from the running module by `scripts/slimcv`).
//!
//! Every sum is made in the order the module's own code makes it, so a
//! result is the module's to the last bit: [`net`] has the network's
//! kernels (138 nodes of four kinds of convolution, an add, a channel
//! scale, a concatenation and two upsamplings; a 96x112 picture of four
//! channels in, a mask out), [`pre`] what makes the network's input of a
//! frame. What comes after the network (the mask cleaned up and brought
//! to the frame's size, the blur or the picture laid in) is not ported
//! yet, and the weights are still read out of the running module: until
//! both are done the app runs the module itself (the crate's root).

pub mod blur;
pub mod convert;
pub mod model;
pub mod net;
pub mod post;
pub mod pre;
pub mod refine;
pub mod track;
