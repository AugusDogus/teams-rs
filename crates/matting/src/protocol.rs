//! The wire between the app and the NVIDIA helper process: frames down its
//! standard input, alphas up its standard output, one reply per frame, in
//! order. Everything is little-endian and fixed-size once the square is
//! known; the buffers on each side are reused frame to frame.
//!
//! ```text
//! helper -> app   "MATT" u32 side u32 alpha_side          (once, when ready)
//! app -> helper   "FRAM" u32 side  then side*side*3 bytes RGB
//! app -> helper   "RSET"                                 (forget the person: a new camera)
//! helper -> app   "ALPH" u32 alpha_side u8 present then alpha_side^2 f32
//! ```

use std::io::{self, Read, Write};

pub const HELLO: &[u8; 4] = b"MATT";
pub const FRAME: &[u8; 4] = b"FRAM";
pub const ALPHA: &[u8; 4] = b"ALPH";
pub const RESET: &[u8; 4] = b"RSET";

/// What the app sends down.
#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    /// A frame of `side`, now in the buffer.
    Frame(u32),
    Reset,
}

fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn expect(r: &mut impl Read, tag: &[u8; 4]) -> io::Result<()> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    if &b != tag {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("expected {} on the matting pipe, got {:?}", String::from_utf8_lossy(tag), b)));
    }
    Ok(())
}

/// The helper says it is ready for frames of `side`, answering at `alpha_side`.
pub fn write_hello(w: &mut impl Write, side: u32, alpha_side: u32) -> io::Result<()> {
    w.write_all(HELLO)?;
    w.write_all(&side.to_le_bytes())?;
    w.write_all(&alpha_side.to_le_bytes())?;
    w.flush()
}

pub fn read_hello(r: &mut impl Read) -> io::Result<(u32, u32)> {
    expect(r, HELLO)?;
    Ok((read_u32(r)?, read_u32(r)?))
}

pub fn write_frame(w: &mut impl Write, side: u32, rgb: &[u8]) -> io::Result<()> {
    debug_assert_eq!(rgb.len(), (side * side * 3) as usize);
    w.write_all(FRAME)?;
    w.write_all(&side.to_le_bytes())?;
    w.write_all(rgb)?;
    w.flush()
}

pub fn write_reset(w: &mut impl Write) -> io::Result<()> {
    w.write_all(RESET)?;
    w.flush()
}

/// The next message, a frame landing in `rgb`; `None` when the app has
/// closed the pipe.
pub fn read_message(r: &mut impl Read, rgb: &mut Vec<u8>) -> io::Result<Option<Message>> {
    let mut tag = [0u8; 4];
    match r.read_exact(&mut tag) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    if &tag == RESET {
        return Ok(Some(Message::Reset));
    }
    if &tag != FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "expected a frame on the matting pipe"));
    }
    let side = read_u32(r)?;
    if side == 0 || side > 4096 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("a frame of side {side}")));
    }
    rgb.resize((side * side * 3) as usize, 0);
    r.read_exact(rgb)?;
    Ok(Some(Message::Frame(side)))
}

pub fn write_alpha(w: &mut impl Write, alpha_side: u32, present: bool, alpha: &[f32]) -> io::Result<()> {
    debug_assert_eq!(alpha.len(), (alpha_side * alpha_side) as usize);
    w.write_all(ALPHA)?;
    w.write_all(&alpha_side.to_le_bytes())?;
    w.write_all(&[u8::from(present)])?;
    // One write of the whole plane: f32s are little-endian on every target we build.
    let bytes: Vec<u8> = alpha.iter().flat_map(|a| a.to_le_bytes()).collect();
    w.write_all(&bytes)?;
    w.flush()
}

/// The reply to a frame into `alpha`: its side and whether a person is in view.
pub fn read_alpha(r: &mut impl Read, alpha: &mut Vec<f32>, scratch: &mut Vec<u8>) -> io::Result<(u32, bool)> {
    expect(r, ALPHA)?;
    let side = read_u32(r)?;
    if side == 0 || side > 4096 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("an alpha of side {side}")));
    }
    let mut present = [0u8; 1];
    r.read_exact(&mut present)?;
    let n = (side * side) as usize;
    scratch.resize(n * 4, 0);
    r.read_exact(scratch)?;
    alpha.clear();
    alpha.extend(scratch.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
    Ok((side, present[0] != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_and_an_alpha_round_trip() {
        let mut pipe = Vec::new();
        write_hello(&mut pipe, 8, 4).unwrap();
        write_frame(&mut pipe, 2, &[1; 12]).unwrap();
        write_alpha(&mut pipe, 2, true, &[0., 0.5, 1., 0.25]).unwrap();
        let mut r = pipe.as_slice();
        assert_eq!(read_hello(&mut r).unwrap(), (8, 4));
        let mut rgb = Vec::new();
        assert_eq!(read_message(&mut r, &mut rgb).unwrap(), Some(Message::Frame(2)));
        assert_eq!(rgb, vec![1; 12]);
        let (mut alpha, mut scratch) = (Vec::new(), Vec::new());
        assert_eq!(read_alpha(&mut r, &mut alpha, &mut scratch).unwrap(), (2, true));
        assert_eq!(alpha, vec![0., 0.5, 1., 0.25]);
        assert_eq!(read_message(&mut r, &mut rgb).unwrap(), None);
        let mut pipe = Vec::new();
        write_reset(&mut pipe).unwrap();
        assert_eq!(read_message(&mut pipe.as_slice(), &mut rgb).unwrap(), Some(Message::Reset));
    }

    #[test]
    fn a_wrong_tag_is_an_error() {
        let mut r: &[u8] = b"NOPE\0\0\0\0";
        assert!(read_hello(&mut r).is_err());
    }
}
