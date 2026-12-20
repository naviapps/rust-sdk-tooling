//! Thread-bound GDI capture for Windows verification tools.

#![cfg(windows)]

use std::{io, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, INVALID_HANDLE_VALUE},
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
        CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, HBITMAP, HDC,
        HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
    },
    Storage::Xps::PrintWindow,
};

/// An owned, top-down 32-bit DIB. Keep the surface on its creating thread.
///
/// Callers determine capture bounds and verify ownership of the area or window.
pub struct CaptureSurface {
    screen: HDC,
    target: HDC,
    bitmap: HBITMAP,
    previous_bitmap: HGDIOBJ,
    bits: *mut u8,
    byte_count: usize,
    width: i32,
    height: i32,
}

impl CaptureSurface {
    /// Allocate and clear a capture surface with the requested positive dimensions.
    pub fn new(width: i32, height: i32) -> io::Result<Self> {
        if width <= 0 || height <= 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Capture dimensions must be positive",
            ));
        }
        // Bound the row's bit count for native stride calculations and the byte
        // count for both the DIB header and a Rust slice on 32-bit Windows.
        let byte_count = width
            .checked_mul(32)
            .and_then(|row_bits| (row_bits / 8).checked_mul(height))
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "Capture dimensions overflow")
            })?;
        let mut surface = Self {
            screen: unsafe { GetDC(null_mut()) },
            target: null_mut(),
            bitmap: null_mut(),
            previous_bitmap: null_mut(),
            bits: null_mut(),
            byte_count: byte_count as usize,
            width,
            height,
        };
        check(
            !surface.screen.is_null(),
            "Cannot open a screen drawing context",
        )?;
        surface.target = unsafe { CreateCompatibleDC(surface.screen) };
        check(
            !surface.target.is_null(),
            "Cannot allocate a capture drawing context",
        )?;

        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: byte_count as u32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        surface.bitmap = unsafe {
            CreateDIBSection(
                surface.screen,
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                null_mut(),
                0,
            )
        };
        check(
            !surface.bitmap.is_null() && !bits.is_null(),
            "Cannot allocate a capture bitmap",
        )?;
        surface.bits = bits.cast();
        // Initialize even pixels that the window chooses not to paint.
        unsafe { surface.bits.write_bytes(0, surface.byte_count) };

        let previous = unsafe { SelectObject(surface.target, surface.bitmap) };
        check(
            !previous.is_null() && previous != INVALID_HANDLE_VALUE,
            "Cannot select the capture bitmap",
        )?;
        surface.previous_bitmap = previous;
        Ok(surface)
    }

    /// Queue a copy of desktop pixels at the supplied screen coordinates.
    /// Read the result through [Self::pixels_bgrx] to synchronize GDI.
    pub fn copy_desktop(
        &mut self,
        left: i32,
        top: i32,
        include_layered_windows: bool,
    ) -> io::Result<()> {
        let operation = if include_layered_windows {
            SRCCOPY | CAPTUREBLT
        } else {
            SRCCOPY
        };
        check(
            unsafe {
                BitBlt(
                    self.target,
                    0,
                    0,
                    self.width,
                    self.height,
                    self.screen,
                    left,
                    top,
                    operation,
                )
            } != 0,
            "Cannot copy the desktop pixels",
        )
    }

    /// Ask the specified window to paint its entire frame into this surface.
    ///
    /// # Safety
    ///
    /// Supply a handle to the intended window. Its print handlers must finish
    /// all drawing before returning, including any GDI batches on other threads.
    /// They must leave the context and its selected bitmap intact and retain no
    /// access to the context, bitmap or pixels after the call, even on failure.
    pub unsafe fn print_window(&mut self, window: HWND) -> io::Result<()> {
        check(
            unsafe { PrintWindow(window, self.target, 0) } != 0,
            "Cannot print the window into the capture bitmap",
        )
    }

    /// Flush GDI and borrow the tightly packed, top-first rows of BGRX pixels.
    ///
    /// The fourth byte of each pixel has no defined alpha value.
    pub fn pixels_bgrx(&mut self) -> io::Result<&mut [u8]> {
        check(
            unsafe { GdiFlush() } != 0,
            "Cannot synchronize the capture bitmap",
        )?;
        // The live DIB owns byte_count initialized bytes. The exclusive
        // surface borrow prevents new draw calls or deletion during access.
        Ok(unsafe { std::slice::from_raw_parts_mut(self.bits, self.byte_count) })
    }
}

impl Drop for CaptureSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.previous_bitmap.is_null() {
                SelectObject(self.target, self.previous_bitmap);
            }
            if !self.target.is_null() {
                DeleteDC(self.target);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.screen.is_null() {
                ReleaseDC(null_mut(), self.screen);
            }
        }
    }
}

fn check(success: bool, message: &'static str) -> io::Result<()> {
    if success {
        Ok(())
    } else {
        Err(io::Error::other(message))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Graphics::Gdi::SetPixelV;

    #[test]
    fn rejects_nonpositive_dimensions_and_overflow_before_allocation() {
        for (width, height) in [(0, 2), (3, i32::MIN), (i32::MAX, 1), (32_768, 32_768)] {
            assert_eq!(
                CaptureSurface::new(width, height).err().unwrap().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }

    #[test]
    fn owns_zeroed_top_down_pixels_in_a_memory_dc() {
        let mut surface = CaptureSurface::new(3, 2).unwrap();
        assert_eq!(surface.pixels_bgrx().unwrap(), &[0; 24]);

        // Draw only on the allocated DIB. COLORREF stores red in its low byte.
        assert_ne!(unsafe { SetPixelV(surface.target, 0, 0, 0x0033_2211) }, 0);
        assert_ne!(unsafe { SetPixelV(surface.target, 2, 1, 0x0066_5544) }, 0);
        let pixels = surface.pixels_bgrx().unwrap();
        assert_eq!(&pixels[0..3], &[0x33, 0x22, 0x11]);
        assert_eq!(&pixels[20..23], &[0x66, 0x55, 0x44]);

        pixels[4..7].copy_from_slice(&[0x12, 0x34, 0x56]);
        assert_eq!(&surface.pixels_bgrx().unwrap()[4..7], &[0x12, 0x34, 0x56]);
        drop(surface);
        assert_eq!(
            CaptureSurface::new(3, 2).unwrap().pixels_bgrx().unwrap(),
            &[0; 24]
        );
    }
}
