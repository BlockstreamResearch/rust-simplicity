// SPDX-License-Identifier: CC0-1.0

//! Bit Machine Resource Limits
//!
//! Implementation of the Bit Machine, without TCO, as TCO precludes some
//! frame management optimizations which can be used to great benefit.
//!

use super::Frame;
use crate::analysis::IO_EXTRA_FRAMES;
use core::fmt;
use std::error;

const MAX_CELLS: usize = 2 * 1024 * 1024 * 1024 - 1;
const MAX_FRAMES: usize = 1024 * 1024;

// Rounding up to whole bytes and back to bits must fit in usize.
const HARD_MAX_CELLS: usize = usize::MAX - 7;
// Each frame stack is a Vec<Frame> and cannot exceed isize::MAX bytes.
const HARD_MAX_FRAMES: usize = isize::MAX as usize / core::mem::size_of::<Frame>();

/// Resource limits checked by
/// [`BitMachine::for_program_with_limits`](crate::BitMachine::for_program_with_limits).
///
/// Limits are inclusive and capped by platform allocation ceilings.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[must_use]
pub struct Limits {
    max_cells: usize,
    max_frames: usize,
}

impl Limits {
    /// Default limits used by [`BitMachine::for_program`](crate::BitMachine::for_program).
    pub const DEFAULT: Self = Self {
        max_cells: MAX_CELLS,
        max_frames: MAX_FRAMES,
    };

    /// Elements consensus limits (`CELLS_MAX` and `2 * DAG_LEN_MAX`).
    ///
    /// Rust's non-TCO cell bound is conservative relative to C; DAG length is not checked.
    pub const ELEMENTS_CONSENSUS: Self = Self {
        max_cells: 0x50_0000,
        max_frames: 2 * 8_000_000,
    };

    /// Set the maximum number of cells (bits), including input and output.
    pub const fn with_max_cells(mut self, max_cells: usize) -> Self {
        self.max_cells = max_cells;
        self
    }

    /// Set the frame limit, including one input frame and one output frame.
    pub const fn with_max_frames(mut self, max_frames: usize) -> Self {
        self.max_frames = max_frames;
        self
    }

    /// The configured cell limit.
    pub const fn max_cells(&self) -> usize {
        self.max_cells
    }

    /// The configured frame limit.
    pub const fn max_frames(&self) -> usize {
        self.max_frames
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LimitError {
    MaxCellsExceeded {
        /// The number of cells needed by the program.
        got: usize,
        /// The maximum allowed number of cells.
        max: usize,
        /// A description of which cell count exceeded the limit.
        bound: &'static str,
    },
    MaxFramesExceeded {
        /// The number of frames needed by the program.
        got: usize,
        /// The maximum allowed number of frames.
        max: usize,
        /// A description of which frame count exceeded the limit.
        bound: &'static str,
    },
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (limit, got, max, bound) = match self {
            LimitError::MaxCellsExceeded { got, max, bound } => ("cells", got, max, bound),
            LimitError::MaxFramesExceeded { got, max, bound } => ("frames", got, max, bound),
        };
        write!(
            f,
            "maximum number of {} exceeded (needed {}, maximum {}) (bound: {})",
            limit, got, max, bound,
        )
    }
}
impl error::Error for LimitError {}

impl Limits {
    fn check_max_cells(
        &self,
        got: Option<usize>,
        bound: &'static str,
    ) -> Result<usize, LimitError> {
        let max = self.max_cells.min(HARD_MAX_CELLS);
        match got {
            Some(n) if n <= max => Ok(n),
            _ => Err(LimitError::MaxCellsExceeded {
                got: got.unwrap_or(usize::MAX),
                max,
                bound,
            }),
        }
    }

    fn check_max_frames(
        &self,
        got: Option<usize>,
        bound: &'static str,
    ) -> Result<usize, LimitError> {
        let max = self.max_frames.min(HARD_MAX_FRAMES);
        match got {
            Some(n) if n <= max => Ok(n),
            _ => Err(LimitError::MaxFramesExceeded {
                got: got.unwrap_or(usize::MAX),
                max,
                bound,
            }),
        }
    }

    /// Check each bound and return the total cells and frames to allocate.
    pub(super) fn check_program(
        &self,
        program: &crate::RedeemNode,
    ) -> Result<(usize, usize), LimitError> {
        let source_ty_width = program.arrow().source.bit_width();
        let target_ty_width = program.arrow().target.bit_width();
        let bounds = program.bounds();

        self.check_max_cells(Some(source_ty_width), "source type width")?;
        self.check_max_cells(Some(target_ty_width), "target type width")?;
        self.check_max_cells(Some(bounds.extra_cells), "extra cells")?;
        let io_width = self.check_max_cells(
            source_ty_width.checked_add(target_ty_width),
            "source + target type widths",
        )?;
        let total_cells = self.check_max_cells(
            io_width.checked_add(bounds.extra_cells),
            "source + target type widths + extra cells",
        )?;

        self.check_max_frames(Some(bounds.extra_frames), "extra frames")?;
        let total_frames = self.check_max_frames(
            bounds.extra_frames.checked_add(IO_EXTRA_FRAMES),
            "extra frames + fixed overhead",
        )?;
        Ok((total_cells, total_frames))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jet::{Core, CoreEnv};
    use crate::node::CoreConstructible;
    use crate::{types, BitMachine, ConstructNode, Value, Word};
    use std::sync::Arc;

    type Node<'brand> = Arc<ConstructNode<'brand>>;

    fn repeated_pair(mut node: Node<'_>, depth: u32) -> Node<'_> {
        for _ in 0..depth {
            node = Node::pair(&node, &node).unwrap();
        }
        node
    }

    #[test]
    fn exact_cell_and_frame_limits() {
        types::Context::with_context(|ctx| {
            let complement = Node::jet(&ctx, &Core::Complement8);
            let program = Node::comp(&complement, &complement)
                .unwrap()
                .finalize_unpruned()
                .unwrap();
            let limits = Limits::DEFAULT.with_max_cells(24).with_max_frames(3);
            let mut mac = BitMachine::for_program_with_limits(&program, limits).unwrap();
            let input = Value::u8(0x55);
            mac.input(&input).unwrap();
            assert_eq!(mac.exec(&program, &CoreEnv::new()).unwrap(), input);

            assert!(matches!(
                BitMachine::for_program_with_limits(&program, limits.with_max_cells(23)),
                Err(LimitError::MaxCellsExceeded {
                    got: 24,
                    max: 23,
                    ..
                })
            ));
            assert!(matches!(
                BitMachine::for_program_with_limits(&program, limits.with_max_frames(2)),
                Err(LimitError::MaxFramesExceeded { got: 3, max: 2, .. })
            ));
        });
    }

    #[test]
    fn elements_cell_limit_matches_c() {
        use crate::ffi::tests::{ffi::SimplicityErr, run_program, TestUpTo};

        let limits = Limits::ELEMENTS_CONSENSUS;
        types::Context::with_context(|ctx| {
            // Single intermediate frame of 5 * 2^20 bits (CELLS_MAX), then +1 bit.
            let block = repeated_pair(Node::const_word(&ctx, Word::u256([0; 32])), 20 - 8);
            let four = repeated_pair(Arc::clone(&block), 2);
            let exact = Node::pair(&four, &block).unwrap();
            let over = Node::pair(&exact, &Node::const_word(&ctx, Word::u1(0))).unwrap();
            for (output, cells, expected) in [
                (exact, 5_242_880, SimplicityErr::NoError),
                (over, 5_242_881, SimplicityErr::ExecMemory),
            ] {
                let program = Node::comp(&output, &Node::unit(&ctx))
                    .unwrap()
                    .finalize_unpruned()
                    .unwrap();
                let (bytes, witness) = program.to_vec_with_witness();
                let c = run_program(&bytes, &witness, TestUpTo::Everything, None, None).unwrap();
                assert_eq!(c.eval_result, expected);

                BitMachine::for_program(&program).unwrap();
                let result = BitMachine::for_program_with_limits(&program, limits);
                if cells == limits.max_cells() {
                    result.unwrap();
                } else {
                    assert!(matches!(
                        result,
                        Err(LimitError::MaxCellsExceeded {
                            got: 5_242_881,
                            max: 5_242_880,
                            ..
                        })
                    ));
                }
            }
        });
    }

    #[test]
    fn frame_error_reports_frame_limit() {
        let result = Limits::DEFAULT.check_max_frames(Some(MAX_FRAMES + 1), "extra frames");
        assert!(matches!(
            result,
            Err(LimitError::MaxFramesExceeded {
                got,
                max: MAX_FRAMES,
                ..
            }) if got == MAX_FRAMES + 1
        ));
    }
}
