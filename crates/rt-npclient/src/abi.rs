//! Binary layouts shared with games. See `docs/research/npclient-freetrack.md`.

/// `tir_data_t`, filled by `NP_GetData`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TirData {
    pub status: i16,
    pub frame: i16,
    pub cksum: u32,
    pub roll: f32,
    pub pitch: f32,
    pub yaw: f32,
    pub tx: f32,
    pub ty: f32,
    pub tz: f32,
    pub padding: [f32; 9],
}

/// `tir_signature_t`, filled by `NP_GetSignature`.
#[repr(C)]
pub struct TirSignature {
    pub dll: [u8; 200],
    pub app: [u8; 200],
}

/// FreeTrack `FTData`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FtData {
    pub data_id: u32,
    pub cam_width: i32,
    pub cam_height: i32,
    /// Yaw, pitch, roll (radians), x, y, z (mm).
    pub pose: [f32; 6],
    pub raw: [f32; 6],
    /// X1, Y1 .. X4, Y4 image points; unused.
    pub points: [f32; 8],
}

/// Contents of the `FT_SharedMem` file mapping.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FtHeap {
    pub data: FtData,
    pub game_id: i32,
    pub table: [u8; 8],
    pub game_id2: i32,
}

const _: () = {
    assert!(size_of::<TirData>() == 68);
    assert!(size_of::<TirSignature>() == 400);
    assert!(size_of::<FtData>() == 92);
    assert!(size_of::<FtHeap>() == 108);
};
