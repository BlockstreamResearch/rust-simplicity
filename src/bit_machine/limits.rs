// SPDX-License-Identifier: CC0-1.0

//! Bit Machine Resource Limits
//!
//! Implementation of the Bit Machine, without TCO, as TCO precludes some
//! frame management optimizations which can be used to great benefit.
//!

use super::Frame;
use crate::analysis::IO_EXTRA_FRAMES;
use crate::Cost;
use core::fmt;
use std::error;

const MAX_CELLS: usize = 2 * 1024 * 1024 * 1024 - 1;
const MAX_FRAMES: usize = 1024 * 1024;

// Rounding up to whole bytes and back to bits must fit in usize.
const HARD_MAX_CELLS: usize = usize::MAX - 7;
// Each frame stack is a Vec<Frame> and cannot exceed isize::MAX bytes.
const HARD_MAX_FRAMES: usize = isize::MAX as usize / core::mem::size_of::<Frame>();
// A saturated cost cannot be distinguished from an exact cost of u32::MAX.
const HARD_MAX_COST: Cost = Cost::from_milliweight(u32::MAX - 1);

/// Resource limits checked by
/// [`BitMachine::for_program_with_limits`](crate::BitMachine::for_program_with_limits).
///
/// Limits are inclusive and capped by platform allocation ceilings.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[must_use]
pub struct Limits {
    max_cells: usize,
    max_frames: usize,
    max_cost: Option<Cost>,
}

impl Limits {
    /// Default limits used by [`BitMachine::for_program`](crate::BitMachine::for_program).
    ///
    /// These guard local allocations. They allow more cells and fewer frames
    /// than [`Self::ELEMENTS_CONSENSUS`].
    pub const DEFAULT: Self = Self {
        max_cells: MAX_CELLS,
        max_frames: MAX_FRAMES,
        max_cost: None,
    };

    /// Elements consensus limits (`CELLS_MAX`, `2 * DAG_LEN_MAX`, and [`Cost::CONSENSUS_MAX`]).
    ///
    /// Rust's non-TCO cell bound is conservative relative to C; DAG length and witness budget are not checked.
    pub const ELEMENTS_CONSENSUS: Self = Self {
        max_cells: 0x50_0000,
        max_frames: 2 * 8_000_000,
        max_cost: Some(Cost::CONSENSUS_MAX),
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

    /// Set the maximum static cost, or `None` to disable the cost check.
    ///
    /// Static costs saturate at `u32::MAX` milliweight, so the largest
    /// effective limit is `u32::MAX - 1` milliweight.
    pub const fn with_max_cost(mut self, max_cost: Option<Cost>) -> Self {
        self.max_cost = max_cost;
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

    /// The configured cost limit, or `None` if disabled.
    pub const fn max_cost(&self) -> Option<Cost> {
        self.max_cost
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
    MaxCostExceeded {
        /// The program's static cost, saturated at `u32::MAX` milliweight.
        got: Cost,
        /// The maximum allowed cost.
        max: Cost,
    },
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (limit, got, max, bound) = match self {
            LimitError::MaxCellsExceeded { got, max, bound } => ("cells", got, max, bound),
            LimitError::MaxFramesExceeded { got, max, bound } => ("frames", got, max, bound),
            LimitError::MaxCostExceeded { got, max } => {
                return write!(
                    f,
                    "maximum cost exceeded (needed {} milliweight, maximum {} milliweight)",
                    got, max,
                );
            }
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

        if let Some(max) = self.max_cost {
            let max = max.min(HARD_MAX_COST);
            if bounds.cost > max {
                return Err(LimitError::MaxCostExceeded {
                    got: bounds.cost,
                    max,
                });
            }
        }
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
    fn platform_ceilings_cap_configured_limits() {
        let limits = Limits::DEFAULT
            .with_max_cells(usize::MAX)
            .with_max_frames(usize::MAX);
        assert_eq!(
            limits.check_max_cells(Some(HARD_MAX_CELLS), "extra cells"),
            Ok(HARD_MAX_CELLS)
        );
        for got in [Some(HARD_MAX_CELLS + 1), None] {
            assert_eq!(
                limits.check_max_cells(got, "extra cells"),
                Err(LimitError::MaxCellsExceeded {
                    got: got.unwrap_or(usize::MAX),
                    max: HARD_MAX_CELLS,
                    bound: "extra cells",
                })
            );
        }

        assert_eq!(
            limits.check_max_frames(Some(HARD_MAX_FRAMES), "extra frames"),
            Ok(HARD_MAX_FRAMES)
        );
        for got in [Some(HARD_MAX_FRAMES + 1), None] {
            assert_eq!(
                limits.check_max_frames(got, "extra frames"),
                Err(LimitError::MaxFramesExceeded {
                    got: got.unwrap_or(usize::MAX),
                    max: HARD_MAX_FRAMES,
                    bound: "extra frames",
                })
            );
        }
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
                assert_eq!(program.bounds().cost, Cost::from_milliweight(c.cost_bound));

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
    fn cost_limit() {
        types::Context::with_context(|ctx| {
            let unit = Node::unit(&ctx).finalize_unpruned().unwrap();
            let cost = unit.bounds().cost;
            let below = Cost::from_milliweight(99);
            BitMachine::for_program_with_limits(&unit, Limits::DEFAULT.with_max_cost(Some(cost)))
                .unwrap();
            assert_eq!(
                BitMachine::for_program_with_limits(
                    &unit,
                    Limits::DEFAULT.with_max_cost(Some(below))
                )
                .err(),
                Some(LimitError::MaxCostExceeded {
                    got: cost,
                    max: below,
                })
            );

            let mut node = Node::comp(&Node::bit_true(&ctx), &Node::unit(&ctx)).unwrap();
            for _ in 0..23 {
                node = Node::comp(&node, &node).unwrap();
            }
            let expensive = node.finalize_unpruned().unwrap();
            assert!(matches!(
                BitMachine::for_program_with_limits(&expensive, Limits::ELEMENTS_CONSENSUS),
                Err(LimitError::MaxCostExceeded {
                    max: Cost::CONSENSUS_MAX,
                    ..
                })
            ));
            BitMachine::for_program(&expensive).unwrap();

            // Doubling once more saturates the cached cost.
            let saturated = Node::comp(&node, &node)
                .unwrap()
                .finalize_unpruned()
                .unwrap();
            let max = Cost::from_milliweight(u32::MAX);
            let limits = Limits::ELEMENTS_CONSENSUS.with_max_cost(Some(max));
            assert_eq!(
                BitMachine::for_program_with_limits(&saturated, limits).err(),
                Some(LimitError::MaxCostExceeded {
                    got: max,
                    max: Cost::from_milliweight(u32::MAX - 1),
                })
            );
            BitMachine::for_program_with_limits(&saturated, limits.with_max_cost(None)).unwrap();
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
