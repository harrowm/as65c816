//! Where a pass puts bytes. There are four places, each with its own file or function; [`Pass::emit`]
//! picks one and does the bookkeeping they share (the listing and the address):
//!
//! | target | what it is | where it lives |
//! |---|---|---|
//! | `Object` | a section of an object file, for the linker | `emit_object` below |
//! | `Banked` | a WLA-DX section in a bank of a memory map | `sections.rs` |
//! | `Patched` | an existing ROM, through asar's memory map | `patch.rs` |
//! | `Flat` | the image: an address and its bytes | `emit_flat` below |

use super::{Loc, Pass};

/// Where the bytes of the statement being laid out go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Object,
    Banked,
    Patched,
    Flat,
}

impl Pass<'_> {
    /// The target now: an object file's section first, then a section of a banked memory, then a
    /// ROM being patched, and otherwise the flat image.
    pub(super) fn target(&self) -> Target {
        if self.object {
            Target::Object
        } else if self.sec.active() {
            Target::Banked
        } else if self.profile.placement.patch_rom {
            Target::Patched
        } else {
            Target::Flat
        }
    }

    /// Append to the section of the object file being made.
    pub(super) fn emit_object(&mut self, bytes: &[u8]) {
        self.secs[self.cur].bytes.extend_from_slice(bytes);
    }

    /// Put bytes in the image at the current address (on the last pass, and not in a segment that
    /// stays out of the image).
    pub(super) fn emit_flat(&mut self, bytes: &[u8], loc: Loc) {
        if self.last
            && !self
                .segment
                .as_ref()
                .is_some_and(|name| self.uninitialised.contains(name))
        {
            // An address past u32 cannot be placed: `place` refuses it as out of range.
            let at = if self.profile.placement.packed {
                let at = self.packed_next;
                self.packed_next += bytes.len() as i64;
                at
            } else {
                self.pc - self.shift
            };
            let address = u32::try_from(at).unwrap_or(u32::MAX);
            if let Err(e) = self.image.place(address, bytes) {
                self.error("E0018", e.to_string(), loc);
            }
        }
    }
}
