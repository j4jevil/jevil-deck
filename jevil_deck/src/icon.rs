// Copyright 2026 Jyoti Prakash Dutta (j4jevil). SPDX-License-Identifier: AGPL-3.0-or-later
//! Shell icons as PNG for the panel: any shell item (an exe path, or a Start menu entry) through IShellItemImageFactory.

use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::{IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY};
use windows::Win32::Foundation::SIZE;
use windows::core::HSTRING;

const PX: i32 = 64;

pub fn png(parsing_name: &str) -> Option<Vec<u8>> {
    // SAFETY: COM calls on this thread (initialised by the server); the bitmap is read within its own size, then freed.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(parsing_name), None).ok()?;
        let factory: IShellItemImageFactory = windows::core::Interface::cast(&item).ok()?;
        let bmp = factory.GetImage(SIZE { cx: PX, cy: PX }, SIIGBF_ICONONLY).ok()?;
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: PX,
                biHeight: -PX, // top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (PX * PX * 4) as usize];
        let dc = GetDC(None);
        let rows = GetDIBits(dc, bmp, 0, PX as u32, Some(bgra.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(bmp.into());
        if rows == 0 {
            return None;
        }
        // BGRA (premultiplied) -> RGBA
        for p in bgra.chunks_exact_mut(4) {
            let a = u32::from(p[3]);
            let un = |c: u8| if a == 0 { 0 } else { ((u32::from(c) * 255 + a / 2) / a).min(255) as u8 };
            let (b, g, r) = (un(p[0]), un(p[1]), un(p[2]));
            p[0] = r;
            p[1] = g;
            p[2] = b;
        }
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, PX as u32, PX as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().ok()?.write_image_data(&bgra).ok()?;
        Some(out)
    }
}