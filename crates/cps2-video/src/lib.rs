// SPDX-License-Identifier: BSD-3-Clause
// Copyright holders: Paul Leaman, Andreas Naive, Nicola Salmoria.
// Adapted from MAME 0.289, src/mame/capcom/cps1.cpp, cps1_v.cpp and cps2.cpp:
// https://github.com/mamedev/mame/tree/mame0289/src/mame/capcom
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
// 1. Redistributions of source code must retain the above copyright notice,
//    this list of conditions and the following disclaimer.
// 2. Redistributions in binary form must reproduce the above copyright notice,
//    this list of conditions and the following disclaimer in the documentation
//    and/or other materials provided with the distribution.
// 3. Neither the name of the copyright holder nor the names of its contributors
//    may be used to endorse or promote products derived from this software
//    without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.

//! CPS-2 video hardware for hand-translated boards.
//!
//! The hardware behavior follows MAME 0.289's `cps1.cpp`, `cps1_v.cpp`
//! and `cps2.cpp`: graphics layouts, palette DMA, tilemaps, sprite latches
//! and priority masks. Graphics and palette data come from the player's
//! dump and the running board.

pub const WIDTH: usize = 384;
pub const HEIGHT: usize = 224;

/// The most columns [`VideoState::render_wide`] can add on each side: the
/// distance from the start of the hardware's line to the first visible
/// column.
pub const MAX_MARGIN: usize = 64;

const VISIBLE_X: usize = 64;
const VISIBLE_Y: usize = 16;

/// The unshuffled CPS-2 graphics region, packed into four bitplanes.
#[derive(Clone, Debug)]
pub struct Graphics {
    bytes: Vec<u8>,
}

impl Graphics {
    /// Wrap graphics bytes that have already been unshuffled into four planes.
    ///
    /// Rejects empty buffers and lengths that are not multiples of 512 bytes
    /// (the largest tile stride), so tile indexing can never divide by zero.
    pub fn from_decoded(bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() % 512 != 0 {
            return Err(format!(
                "decoded graphics size {:#x} must be a non-zero multiple of 512",
                bytes.len()
            ));
        }
        Ok(Self { bytes })
    }

    /// Unshuffle `ROM_LOAD64_WORD` graphics parts into the four-plane layout
    /// expected by [`VideoState::render`].
    ///
    /// Each entry in `parts` pairs one ROM file's raw bytes with its byte
    /// offset in the graphics load. Every 512 KiB of input expands into a
    /// 2 MiB bank, splitting each four-byte input word across the bank's
    /// two halves.
    pub fn decode_load64_word(size: usize, parts: &[(&[u8], usize)]) -> Result<Self, String> {
        if size == 0 || size % 0x200000 != 0 {
            return Err(format!(
                "graphics region size {size:#x} must be a non-zero multiple of 0x200000"
            ));
        }
        let mut bytes = vec![0u8; size];
        for &(raw, offset) in parts {
            if raw.len() % 0x80000 != 0 {
                return Err(format!(
                    "graphics ROM at offset {offset:#x} has size {:#x}, expected a multiple of 0x80000",
                    raw.len()
                ));
            }
            let group = offset & !0x0f;
            let lane = offset & 0x0f;
            let banks = raw.len() / 0x80000;
            for bank in 0..banks {
                for word in 0..0x20000 {
                    let source = bank * 0x80000 + word * 4;
                    let target = group + bank * 0x200000 + word * 8 + lane;
                    let high = bytes.get_mut(target..target + 2).ok_or_else(|| {
                        format!(
                            "graphics ROM at offset {offset:#x} overflows region size {size:#x}"
                        )
                    })?;
                    high.copy_from_slice(&raw[source..source + 2]);
                    let low = bytes
                        .get_mut(target + 0x100000..target + 0x100002)
                        .ok_or_else(|| {
                            format!(
                                "graphics ROM at offset {offset:#x} overflows region size {size:#x}"
                            )
                        })?;
                    low.copy_from_slice(&raw[source + 2..source + 4]);
                }
            }
        }
        Ok(Self { bytes })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn pen(&self, code: usize, size: usize, x: usize, y: usize, half: usize) -> u8 {
        let stride = match size {
            8 => 64,
            16 => 128,
            32 => 512,
            _ => unreachable!(),
        };
        let code = code % (self.bytes.len() / stride);
        let row = if size == 32 { 16 } else { 8 };
        let offset = code * stride + y * row + (x / 8 + half) * 4;
        let bit = 7 - x % 8;
        (0..4).fold(0, |pen, plane| {
            pen | (((self.bytes[offset + plane] >> bit) & 1) << plane)
        })
    }
}

fn word(bytes: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes([bytes[offset], bytes[offset + 1]])
}

fn base(cps_a: &[u8], register: usize, alignment: usize) -> usize {
    ((usize::from(word(cps_a, register)) * 256) & 0x3ffff) & !(alignment - 1)
}

/// Where a run of entries in the sprite list came from: the object record
/// the board was drawing when it wrote them.
///
/// This is kept beside the board, for whoever draws the picture. It is not
/// in any of the board's memory, the board never reads it, and recording it
/// spends none of the board's time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpriteSource {
    /// The first entry's place in the list, counting from the list's start
    /// at `708000`.
    pub first: u16,
    /// How many entries.
    pub count: u16,
    /// The address of the object record, or of the prepared sprite buffer
    /// the entries were copied from.
    pub record: u32,
}

/// A near layer (scroll 1) laid out whole, 1024 dots wide, for a wide
/// picture to read in place of the board's own 512-dot plane. It is made
/// beside the board and is not part of it.
#[derive(Clone, Debug)]
pub struct NearPlane {
    cells: Vec<u8>,
    /// The layer's place across, from its record. The scroll register
    /// holds the place less 64, but only to 512 dots, which is not enough
    /// to say where in a plane 1024 dots wide the view is.
    pub place: usize,
}

impl Default for NearPlane {
    fn default() -> Self {
        Self::new()
    }
}

impl NearPlane {
    pub const COLUMNS: usize = 128;
    pub const ROWS: usize = 64;

    /// An empty plane.
    pub fn new() -> Self {
        Self {
            cells: vec![0; Self::COLUMNS * Self::ROWS * 4],
            place: 0,
        }
    }

    /// Put a cell's tile word and attribute word at a column and row.
    pub fn set(&mut self, column: usize, row: usize, cell: [u8; 4]) {
        let at = (column * Self::ROWS + row) * 4;
        self.cells[at..at + 4].copy_from_slice(&cell);
    }

    /// The cell at a column and row.
    pub fn cell(&self, column: usize, row: usize) -> &[u8] {
        let at = (column * Self::ROWS + row) * 4;
        &self.cells[at..at + 4]
    }
}

/// The palette and sprite data that survive writes to their source RAM.
#[derive(Clone, Debug)]
pub struct VideoState {
    palette: Vec<u8>,
    objects: Vec<u8>,
    object_priority: u16,
    sources: Vec<SpriteSource>,
    partial: Vec<u8>,
    next_line: usize,
}

impl Default for VideoState {
    fn default() -> Self {
        Self {
            palette: vec![0; 0x1800],
            objects: vec![0; 0x2000],
            object_priority: 0,
            sources: Vec::new(),
            partial: Vec::new(),
            next_line: 0,
        }
    }
}

impl VideoState {
    /// Restore observed hardware latches, as used by reference captures.
    pub fn from_latches(palette: &[u8], objects: &[u8], priority: u16) -> Self {
        assert_eq!(palette.len(), 0x1800);
        assert_eq!(objects.len(), 0x2000);
        Self {
            palette: palette.to_vec(),
            objects: objects.to_vec(),
            object_priority: priority,
            sources: Vec::new(),
            partial: Vec::new(),
            next_line: 0,
        }
    }

    pub fn palette(&self) -> &[u8] {
        &self.palette
    }

    pub fn objects(&self) -> &[u8] {
        &self.objects
    }

    /// The object priority register latched with the object list.
    pub fn object_priority(&self) -> u16 {
        self.object_priority
    }

    /// A write to CPS-A's palette base triggers this copy in MAME.
    /// Leading disabled pages do not advance the graphics-RAM source.
    pub fn palette_dma(&mut self, gfx: &[u8], cps_a: &[u8], cps_b: &[u8]) -> Result<(), String> {
        let start = base(cps_a, 0x0a, 0x400);
        let control = word(cps_b, 0x30);
        let mut source = start;
        for page in 0..6 {
            if control & (1 << page) != 0 {
                let data = gfx.get(source..source + 0x400).ok_or_else(|| {
                    format!("palette source {source:05x} is outside graphics RAM")
                })?;
                self.palette[page * 0x400..(page + 1) * 0x400].copy_from_slice(data);
                source += 0x400;
            } else if source != start {
                source += 0x400;
            }
        }
        Ok(())
    }

    /// Vblank latches the selected object RAM and its priority register.
    /// Object X/Y offsets remain live and are passed to `render`.
    pub fn latch_objects(&mut self, selected: &[u8], priority: u16) {
        assert_eq!(selected.len(), self.objects.len());
        self.objects.copy_from_slice(selected);
        self.object_priority = priority;
    }

    /// Keep where the latched list's entries came from, beside it.
    pub fn latch_sources(&mut self, sources: &[SpriteSource]) {
        self.sources.clear();
        self.sources.extend_from_slice(sources);
    }

    /// Where the entries of the latched sprite list came from, in the
    /// order the board drew them. Empty for a state restored from a
    /// capture, which records no sources.
    pub fn sprite_sources(&self) -> &[SpriteSource] {
        &self.sources
    }

    /// Render the visible 384x224 area in the capture's B, G, R, A order.
    pub fn render(
        &self,
        graphics: &Graphics,
        gfx: &[u8],
        cps_a: &[u8],
        cps_b: &[u8],
        output: &[u8],
    ) -> Result<Vec<u8>, String> {
        self.render_wide(graphics, gfx, cps_a, cps_b, output, 0)
    }

    /// Render the visible area with `margin` more columns on each side, in
    /// the capture's B, G, R, A order: `384 + 2 * margin` by 224 pixels.
    ///
    /// The extra columns show what the video hardware holds beside the
    /// screen: the scroll layers' tiles there, and the parts of objects
    /// that reach past the edge. The board is not asked for anything and
    /// nothing in it changes. `margin` is at most [`MAX_MARGIN`], which is
    /// as far left as the hardware's own line reaches.
    pub fn render_wide(
        &self,
        graphics: &Graphics,
        gfx: &[u8],
        cps_a: &[u8],
        cps_b: &[u8],
        output: &[u8],
        margin: usize,
    ) -> Result<Vec<u8>, String> {
        self.render_wide_near(graphics, gfx, cps_a, cps_b, output, margin, None)
    }

    /// [`VideoState::render_wide`], with scroll 1 read from `near` when
    /// one is given, in place of the board's own plane.
    #[allow(clippy::too_many_arguments)]
    pub fn render_wide_near(
        &self,
        graphics: &Graphics,
        gfx: &[u8],
        cps_a: &[u8],
        cps_b: &[u8],
        output: &[u8],
        margin: usize,
        near: Option<&NearPlane>,
    ) -> Result<Vec<u8>, String> {
        let mut out = vec![0; (WIDTH + 2 * margin) * HEIGHT * 4];
        Self::render_band(
            &self.palette,
            &self.objects,
            self.object_priority,
            graphics,
            gfx,
            cps_a,
            cps_b,
            output,
            margin,
            near,
            0,
            HEIGHT,
            &mut out,
        )?;
        Ok(out)
    }

    /// Render scanlines up through hardware `vpos` using the current register
    /// state, matching MAME 0.289's `cps_state::raster_irq` partial update.
    pub fn update_partial(
        &mut self,
        vpos: usize,
        graphics: &Graphics,
        gfx: &[u8],
        cps_a: &[u8],
        cps_b: &[u8],
        output: &[u8],
    ) -> Result<(), String> {
        if !(VISIBLE_Y..VISIBLE_Y + HEIGHT).contains(&vpos) {
            return Ok(());
        }
        let end = vpos - VISIBLE_Y + 1;
        if end <= self.next_line {
            return Ok(());
        }
        if self.partial.is_empty() {
            self.partial = vec![0; WIDTH * HEIGHT * 4];
        }
        let start = self.next_line;
        Self::render_band(
            &self.palette,
            &self.objects,
            self.object_priority,
            graphics,
            gfx,
            cps_a,
            cps_b,
            output,
            0,
            None,
            start,
            end,
            &mut self.partial[start * WIDTH * 4..end * WIDTH * 4],
        )?;
        self.next_line = end;
        Ok(())
    }

    /// Finish the frame started by [`VideoState::update_partial`], or render
    /// the whole visible frame if no partial updates ran this frame.
    pub fn render_frame(
        &mut self,
        graphics: &Graphics,
        gfx: &[u8],
        cps_a: &[u8],
        cps_b: &[u8],
        output: &[u8],
    ) -> Result<Vec<u8>, String> {
        if self.next_line == 0 {
            return self.render(graphics, gfx, cps_a, cps_b, output);
        }
        if self.next_line < HEIGHT {
            let start = self.next_line;
            Self::render_band(
                &self.palette,
                &self.objects,
                self.object_priority,
                graphics,
                gfx,
                cps_a,
                cps_b,
                output,
                0,
                None,
                start,
                HEIGHT,
                &mut self.partial[start * WIDTH * 4..],
            )?;
        }
        self.next_line = 0;
        Ok(std::mem::take(&mut self.partial))
    }

    #[allow(clippy::too_many_arguments)]
    fn render_band(
        palette: &[u8],
        objects: &[u8],
        object_priority: u16,
        graphics: &Graphics,
        gfx: &[u8],
        cps_a: &[u8],
        cps_b: &[u8],
        output: &[u8],
        margin: usize,
        near: Option<&NearPlane>,
        y_start: usize,
        y_end: usize,
        out: &mut [u8],
    ) -> Result<(), String> {
        assert!(margin <= MAX_MARGIN, "the margin is at most {MAX_MARGIN}");
        let width = WIDTH + 2 * margin;
        let rows = y_end - y_start;
        assert_eq!(out.len(), width * rows * 4);
        let video_control = word(cps_a, 0x22);
        let flip = video_control & 0x8000 != 0;
        let colors: Vec<u32> = palette
            .chunks_exact(2)
            .map(|p| {
                let value = u16::from_be_bytes([p[0], p[1]]);
                let brightness = 15 + (u32::from(value >> 12) * 2);
                let channel = |shift: u32| u32::from((value >> shift) & 15u16) * 17 * brightness / 45;
                0xff000000 | (channel(8) << 16) | (channel(4) << 8) | channel(0)
            })
            .collect();
        let mut pixels = vec![0x0bffusize; width * rows];
        let mut priority = vec![0u8; pixels.len()];
        let layer_control = word(cps_b, 0x26);
        let mut layers: [usize; 4] =
            std::array::from_fn(|i| usize::from((layer_control >> (6 + i * 2)) & 3));
        let mut levels: [u16; 4] = layers.map(|layer| (object_priority >> (4 * layer)) & 15);
        for i in 0..3 {
            if layers[i] == 0 {
                layers[i] = layers[i + 1];
                layers[i + 1] = 0;
                levels[i] = levels[i + 1];
            }
        }
        let mut masks = [0u32; 8];
        masks[0] = 0xff;
        let mut first = 0xaa;
        let mut second = 0xcc;
        if levels[0] > levels[1] {
            first &= !0x88;
        }
        if levels[0] > levels[2] {
            first &= !0xa0;
        }
        if levels[1] > levels[2] {
            second &= !0xc0;
        }
        for (object, slot) in masks.iter_mut().enumerate().skip(1) {
            *slot = if levels[..3].iter().all(|level| object as u16 <= *level) {
                0xfe
            } else {
                let mut mask = 0;
                if object as u16 <= levels[0] {
                    mask |= first;
                }
                if object as u16 <= levels[1] {
                    mask |= second;
                }
                if object as u16 <= levels[2] {
                    mask |= 0xf0;
                }
                mask
            };
        }
        for (order, layer) in layers[..3].iter().copied().enumerate() {
            if layer == 0
                || layer_control & (1 << layer) == 0
                || (layer > 1 && video_control & (1 << layer) == 0)
            {
                continue;
            }
            let size = 4 << layer;
            let scroll_x = usize::from(word(cps_a, 0x0c + (layer - 1) * 4));
            let scroll_y = usize::from(word(cps_a, 0x0e + (layer - 1) * 4));
            let tile_base = base(cps_a, layer * 2, 0x4000);
            let tilemap = gfx
                .get(tile_base..tile_base + 0x4000)
                .ok_or_else(|| format!("layer {layer} source is outside graphics RAM"))?;
            for sy in y_start..y_end {
                let raw_y = if flip {
                    255 - (sy + VISIBLE_Y)
                } else {
                    sy + VISIBLE_Y
                };
                let wy = (raw_y + scroll_y) & (size * 64 - 1);
                let row_scroll = if layer == 2 && video_control & 1 != 0 {
                    let row = (raw_y + usize::from(word(cps_a, 0x20))) & 0x3ff;
                    let address = base(cps_a, 0x08, 0x800) + row * 2;
                    let bytes = gfx
                        .get(address..address + 2)
                        .ok_or("row-scroll source is outside graphics RAM")?;
                    usize::from(u16::from_be_bytes([bytes[0], bytes[1]]))
                } else {
                    0
                };
                let whole = if layer == 1 { near } else { None };
                // In a whole near layer the register says where the view
                // is to 512 dots. Of the two places that leaves, take the
                // one nearer the layer's record.
                let scroll_x = match whole {
                    Some(plane) => {
                        let low = scroll_x & 0x1ff;
                        let want = (plane.place + 0x400 - 0x40) & 0x3ff;
                        let apart = |at: usize| {
                            let d = (at + 0x400 - want) & 0x3ff;
                            d.min(0x400 - d)
                        };
                        if apart(low) <= apart(low + 0x200) {
                            low
                        } else {
                            low + 0x200
                        }
                    }
                    None => scroll_x,
                };
                for sx in 0..width {
                    let across = if whole.is_some() {
                        NearPlane::COLUMNS * 8
                    } else {
                        size * 64
                    };
                    let eff_x = if flip {
                        (511 + margin) - (sx + VISIBLE_X)
                    } else {
                        sx + VISIBLE_X - margin
                    };
                    let wx = (eff_x + scroll_x + row_scroll) & (across - 1);
                    let col = wx / size;
                    let row = wy / size;
                    let column_height = 256 / size;
                    let low = column_height - 1;
                    // The cell's place in the board's plane. A whole near
                    // layer keeps the half of the tile sheet the board's
                    // plane would give the same column.
                    let index = (row & low) + ((col & 63) * column_height) + ((row & !low) << 6);
                    let cell = match whole {
                        Some(plane) => plane.cell(col, row),
                        None => &tilemap[index * 4..index * 4 + 4],
                    };
                    let raw_code = usize::from(word(cell, 0));
                    let code = if layer == 3 {
                        raw_code & 0x3fff
                    } else {
                        raw_code
                    };
                    let attribute = word(cell, 2);
                    let x = if attribute & 0x20 != 0 {
                        size - 1 - wx % size
                    } else {
                        wx % size
                    };
                    let y = if attribute & 0x40 != 0 {
                        size - 1 - wy % size
                    } else {
                        wy % size
                    };
                    let mapped = code
                        + 0x800000
                            / match size {
                                8 => 64,
                                16 => 128,
                                32 => 512,
                                _ => unreachable!(),
                            };
                    let half = if layer == 1 { (index >> 5) & 1 } else { 0 };
                    let pen = graphics.pen(mapped, size, x, y, half);
                    if pen != 15 {
                        let pixel = (sy - y_start) * width + sx;
                        pixels[pixel] =
                            layer * 512 + usize::from(attribute & 31) * 16 + usize::from(pen);
                        priority[pixel] |= 1 << order;
                    }
                }
            }
        }
        let end = objects
            .chunks_exact(8)
            .position(|entry| word(entry, 2) >= 0x8000 || word(entry, 6) >= 0xff00)
            .unwrap_or(1024);
        let x_offset = 64 - i32::from(word(output, 8));
        let y_offset = 16 - i32::from(word(output, 10));
        for entry in objects[..end * 8].chunks_exact(8).rev() {
            let mut x = i32::from(word(entry, 0));
            let mut y = i32::from(word(entry, 2));
            let level = ((x >> 13) & 7) as usize;
            let code = usize::from(word(entry, 4)) + (((y as usize) & 0x6000) << 3);
            let attribute = word(entry, 6);
            let flip_x = attribute & 0x20 != 0;
            let flip_y = attribute & 0x40 != 0;
            let draw_flip_x = flip_x ^ flip;
            let draw_flip_y = flip_y ^ flip;
            if attribute & 0x80 != 0 {
                x += i32::from(word(output, 8));
                y += i32::from(word(output, 10));
            }
            let nx = usize::from((attribute >> 8) & 15) + 1;
            let ny = usize::from(attribute >> 12) + 1;
            for ty in 0..ny {
                let sy_hw = (y + ty as i32 * 16 + y_offset) & 0x3ff;
                let top = if flip { 256 - 16 - sy_hw } else { sy_hw } - VISIBLE_Y as i32;
                for tx in 0..nx {
                    let sx_hw = (x + tx as i32 * 16 + x_offset) & 0x3ff;
                    let left = if flip { 512 - 16 - sx_hw } else { sx_hw }
                        - VISIBLE_X as i32
                        + margin as i32;
                    if left >= width as i32
                        || top >= y_end as i32
                        || left <= -16
                        || top + 16 <= y_start as i32
                    {
                        continue;
                    }
                    let row = if flip_y { ny - 1 - ty } else { ty };
                    let tile = if flip_x {
                        code + nx - 1 - tx + row * 16
                    } else if flip_y {
                        code + tx + row * 16
                    } else {
                        (code & !15) + ((code + tx) & 15) + row * 16
                    };
                    for py in 0..16 {
                        let sy = top + py as i32;
                        if !(y_start as i32..y_end as i32).contains(&sy) {
                            continue;
                        }
                        for px in 0..16 {
                            let sx = left + px as i32;
                            if !(0..width as i32).contains(&sx) {
                                continue;
                            }
                            let pen = graphics.pen(
                                tile,
                                16,
                                if draw_flip_x { 15 - px } else { px },
                                if draw_flip_y { 15 - py } else { py },
                                0,
                            );
                            if pen == 15 {
                                continue;
                            }
                            let pixel = (sy as usize - y_start) * width + sx as usize;
                            if (1u32 << priority[pixel]) & (masks[level] | 0x80000000) == 0 {
                                pixels[pixel] = usize::from(attribute & 31) * 16 + usize::from(pen);
                            }
                            priority[pixel] = 31;
                        }
                    }
                }
            }
        }
        for (slot, pen) in out.chunks_exact_mut(4).zip(pixels) {
            slot.copy_from_slice(&colors[pen].to_le_bytes());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_load64_word_validates_sizes_and_splits_halves() {
        assert!(Graphics::decode_load64_word(0, &[]).is_err());
        assert!(Graphics::decode_load64_word(0x100000, &[]).is_err());
        let bad = vec![0u8; 0x1000];
        assert!(Graphics::decode_load64_word(0x200000, &[(&bad, 0)]).is_err());

        let mut part = vec![0u8; 0x80000];
        part[0..4].copy_from_slice(&[0x11, 0x22, 0x33, 0x44]);
        let gfx = Graphics::decode_load64_word(0x200000, &[(&part, 2)]).unwrap();
        assert_eq!(&gfx.bytes()[2..4], &[0x11, 0x22]);
        assert_eq!(&gfx.bytes()[0x100002..0x100004], &[0x33, 0x44]);
    }

    #[test]
    fn from_decoded_rejects_empty_and_too_small_buffers() {
        assert!(Graphics::from_decoded(Vec::new()).is_err());
        assert!(Graphics::from_decoded(vec![0; 64]).is_err());
        assert!(Graphics::from_decoded(vec![0; 511]).is_err());

        let graphics = Graphics::from_decoded(vec![0; 512]).unwrap();
        let state = VideoState::default();
        let mut cps_b = [0u8; 0x40];
        cps_b[0x27] = 0x42;
        let frame = state
            .render(&graphics, &[0; 0x30000], &[0; 0x40], &cps_b, &[0; 12])
            .unwrap();
        assert_eq!(frame.len(), WIDTH * HEIGHT * 4);
    }

    #[test]
    fn palette_dma_skips_leading_disabled_pages() {
        let mut gfx = vec![0u8; 0x4000];
        gfx[0..0x400].fill(0xaa);
        gfx[0x400..0x800].fill(0xbb);
        let mut cps_a = [0u8; 0x40];
        let mut cps_b = [0u8; 0x40];
        cps_a[0x0a..0x0c].copy_from_slice(&0x0000u16.to_be_bytes());
        // Enable pages 1 and 3 only (bit 0 disabled -> source stays at 0).
        cps_b[0x30..0x32].copy_from_slice(&0b001010u16.to_be_bytes());
        let mut state = VideoState::default();
        state.palette_dma(&gfx, &cps_a, &cps_b).unwrap();
        assert_eq!(state.palette()[0..0x400], [0; 0x400]);
        assert_eq!(state.palette()[0x400..0x800], [0xaa; 0x400]);
        assert_eq!(state.palette()[0x800..0xc00], [0; 0x400]);
    }

    #[test]
    fn render_produces_backdrop_bgra_frame() {
        let graphics = Graphics::from_decoded(vec![0; 0x200000]).unwrap();
        let mut state = VideoState::default();
        let mut palette = vec![0u8; 0x1800];
        // Backdrop color is palette index 0x0bff: brightness 0x0, R=15, G=0, B=0.
        palette[0x0bff * 2..0x0bff * 2 + 2].copy_from_slice(&0x0f00u16.to_be_bytes());
        state = VideoState::from_latches(&palette, state.objects(), 0);
        let frame = state
            .render(&graphics, &[0; 0x30000], &[0; 0x40], &[0; 0x40], &[0; 12])
            .unwrap();
        assert_eq!(frame.len(), WIDTH * HEIGHT * 4);
        assert_eq!(&frame[0..4], &[0, 0, 85, 255]);
    }

    #[test]
    fn flip_screen_rotates_tiles_and_sprites_180_degrees() {
        // Fill all 4 bitplanes with pen 15 (transparent), except pixel (1, 2)
        // in tile 0 (shared by 8x8 layer 1 and 16x16 sprite 0) which is pen 1.
        let mut gfx_rom = vec![0xffu8; 0x200000];
        for p in 1..4 {
            gfx_rom[2 * 8 + p] &= !(1 << (7 - 1));
        }
        let graphics = Graphics::from_decoded(gfx_rom).unwrap();

        let mut palette = vec![0u8; 0x1800];
        // Sprite palette 0 pen 1 = bright green (0xf0f0).
        palette[2..4].copy_from_slice(&0xf0f0u16.to_be_bytes());
        // Layer 1 palette 0 pen 1 = bright red (0xff00).
        let l1_idx = 512 + 1;
        palette[l1_idx * 2..l1_idx * 2 + 2].copy_from_slice(&0xff00u16.to_be_bytes());

        // Single 16x16 sprite at visible (10, 20) with priority 7, code 0, palette 0.
        let mut objects = vec![0u8; 0x2000];
        objects[0..2].copy_from_slice(&(((7u16 << 13) | 10).to_be_bytes()));
        objects[2..4].copy_from_slice(&20u16.to_be_bytes());
        objects[4..6].copy_from_slice(&0u16.to_be_bytes());
        objects[6..8].copy_from_slice(&0u16.to_be_bytes());
        objects[10..12].copy_from_slice(&0x8000u16.to_be_bytes());

        let mut gfx = vec![0u8; 0x30000];
        // Layer 1 at base 0x0000: all cells tile 1 (transparent) except visible (0, 0).
        for cell in gfx[0..0x4000].chunks_exact_mut(4) {
            cell[0..2].copy_from_slice(&1u16.to_be_bytes());
        }
        let col = VISIBLE_X / 8;
        let row = VISIBLE_Y / 8;
        let index = (row & 31) + ((col & 63) * 32) + ((row & !31) << 6);
        gfx[index * 4..index * 4 + 2].copy_from_slice(&0u16.to_be_bytes());

        let state = VideoState::from_latches(&palette, &objects, 0);
        let mut cps_a = [0u8; 0x40];
        let mut cps_b = [0u8; 0x40];
        // Enable layer 1 in order slot 0.
        cps_b[0x26..0x28].copy_from_slice(&0x0042u16.to_be_bytes());
        let normal = state
            .render(&graphics, &gfx, &cps_a, &cps_b, &[0; 12])
            .unwrap();
        cps_a[0x22..0x24].copy_from_slice(&0x8000u16.to_be_bytes());
        let flipped = state
            .render(&graphics, &gfx, &cps_a, &cps_b, &[0; 12])
            .unwrap();

        let px = |buf: &[u8], x: usize, y: usize| -> [u8; 4] {
            let off = (y * WIDTH + x) * 4;
            buf[off..off + 4].try_into().unwrap()
        };
        // Normal layer 1 pixel is at (1, 2), sprite pixel is at (11, 22).
        let red = px(&normal, 1, 2);
        let green = px(&normal, 11, 22);
        assert_ne!(red, [0, 0, 0, 255]);
        assert_ne!(green, [0, 0, 0, 255]);
        assert_ne!(red, green);
        assert_eq!(px(&flipped, WIDTH - 1 - 1, HEIGHT - 1 - 2), red);
        assert_eq!(px(&flipped, WIDTH - 1 - 11, HEIGHT - 1 - 22), green);
    }

    #[test]
    fn update_partial_splits_frame_across_scanlines_and_ignores_vblank() {
        let graphics = Graphics::from_decoded(vec![0; 0x200000]).unwrap();
        let mut pal1 = vec![0u8; 0x1800];
        pal1[0x0bff * 2..0x0bff * 2 + 2].copy_from_slice(&0x0f00u16.to_be_bytes());
        let mut pal2 = vec![0u8; 0x1800];
        pal2[0x0bff * 2..0x0bff * 2 + 2].copy_from_slice(&0x000fu16.to_be_bytes());

        let mut state = VideoState::from_latches(&pal1, &[0; 0x2000], 0);
        state
            .update_partial(VISIBLE_Y + 100, &graphics, &[0; 0x30000], &[0; 0x40], &[0; 0x40], &[0; 12])
            .unwrap();
        state.palette.copy_from_slice(&pal2);
        let frame = state
            .render_frame(&graphics, &[0; 0x30000], &[0; 0x40], &[0; 0x40], &[0; 12])
            .unwrap();
        assert_eq!(&frame[(100 * WIDTH) * 4..(100 * WIDTH) * 4 + 4], &[0, 0, 85, 255]);
        assert_eq!(&frame[(101 * WIDTH) * 4..(101 * WIDTH) * 4 + 4], &[85, 0, 0, 255]);

        // Vblank call after render_frame must be ignored and leave next_line at 0.
        state
            .update_partial(245, &graphics, &[0; 0x30000], &[0; 0x40], &[0; 0x40], &[0; 12])
            .unwrap();
        assert_eq!(state.next_line, 0);
        let next = state
            .render_frame(&graphics, &[0; 0x30000], &[0; 0x40], &[0; 0x40], &[0; 12])
            .unwrap();
        assert_eq!(&next[0..4], &[85, 0, 0, 255]);
    }
}
