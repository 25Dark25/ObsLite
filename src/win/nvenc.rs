use std::ffi::{CStr, c_char, c_void};
use std::sync::Arc;

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11Texture2D};
use windows::Win32::Media::MediaFoundation::{IMFMediaType, MF_MT_MPEG_SEQUENCE_HEADER};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::core::{GUID, Interface, s, w};

use crate::media::Packet;

const OPEN_ENCODE_SESSION_EX_PARAMS_SIZE: usize = 1552;
const OPEN_ENCODE_SESSION_EX_PARAMS_DEVICETYPE: usize = 4;
const OPEN_ENCODE_SESSION_EX_PARAMS_DEVICE: usize = 8;
const OPEN_ENCODE_SESSION_EX_PARAMS_APIVERSION: usize = 24;
const FUNCTION_LIST_SIZE: usize = 2552;
const FUNCTION_LIST_NVENCOPENENCODESESSIONEX: usize = 240;
const FUNCTION_LIST_NVENCGETENCODEPRESETCONFIGEX: usize = 320;
const FUNCTION_LIST_NVENCINITIALIZEENCODER: usize = 96;
const FUNCTION_LIST_NVENCCREATEBITSTREAMBUFFER: usize = 120;
const FUNCTION_LIST_NVENCDESTROYBITSTREAMBUFFER: usize = 128;
const FUNCTION_LIST_NVENCREGISTERRESOURCE: usize = 248;
const FUNCTION_LIST_NVENCUNREGISTERRESOURCE: usize = 256;
const FUNCTION_LIST_NVENCMAPINPUTRESOURCE: usize = 208;
const FUNCTION_LIST_NVENCUNMAPINPUTRESOURCE: usize = 216;
const FUNCTION_LIST_NVENCENCODEPICTURE: usize = 136;
const FUNCTION_LIST_NVENCLOCKBITSTREAM: usize = 144;
const FUNCTION_LIST_NVENCUNLOCKBITSTREAM: usize = 152;
const FUNCTION_LIST_NVENCGETSEQUENCEPARAMS: usize = 184;
const FUNCTION_LIST_NVENCDESTROYENCODER: usize = 224;
const FUNCTION_LIST_NVENCGETLASTERRORSTRING: usize = 304;
const PRESET_CONFIG_SIZE: usize = 5128;
const PRESET_CONFIG_PRESETCFG: usize = 8;
const CONFIG_SIZE: usize = 3584;
const CONFIG_VERSION: usize = 0;
const CONFIG_PROFILEGUID: usize = 4;
const CONFIG_GOPLENGTH: usize = 20;
const CONFIG_FRAMEINTERVALP: usize = 24;
const CONFIG_RCPARAMS_VERSION: usize = 40;
const CONFIG_RCPARAMS_RATECONTROLMODE: usize = 44;
const CONFIG_RCPARAMS_AVERAGEBITRATE: usize = 60;
const CONFIG_RCPARAMS_MAXBITRATE: usize = 64;
const CONFIG_ENCODECODECCONFIG_H264CONFIG_IDRPERIOD: usize = 176;
const CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_VIDEOSIGNALTYPEPRESENTFLAG: usize = 248;
const CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_VIDEOFORMAT: usize = 252;
const CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_VIDEOFULLRANGEFLAG: usize = 256;
const CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_COLOURDESCRIPTIONPRESENTFLAG: usize = 260;
const CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_COLOURPRIMARIES: usize = 264;
const CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_TRANSFERCHARACTERISTICS: usize = 268;
const CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_COLOURMATRIX: usize = 272;
const INITIALIZE_PARAMS_SIZE: usize = 1808;
const INITIALIZE_PARAMS_ENCODEGUID: usize = 4;
const INITIALIZE_PARAMS_PRESETGUID: usize = 20;
const INITIALIZE_PARAMS_ENCODEWIDTH: usize = 36;
const INITIALIZE_PARAMS_ENCODEHEIGHT: usize = 40;
const INITIALIZE_PARAMS_DARWIDTH: usize = 44;
const INITIALIZE_PARAMS_DARHEIGHT: usize = 48;
const INITIALIZE_PARAMS_FRAMERATENUM: usize = 52;
const INITIALIZE_PARAMS_FRAMERATEDEN: usize = 56;
const INITIALIZE_PARAMS_ENABLEPTD: usize = 64;
const INITIALIZE_PARAMS_ENCODECONFIG: usize = 88;
const INITIALIZE_PARAMS_MAXENCODEWIDTH: usize = 96;
const INITIALIZE_PARAMS_MAXENCODEHEIGHT: usize = 100;
const INITIALIZE_PARAMS_TUNINGINFO: usize = 136;
const CREATE_BITSTREAM_BUFFER_SIZE: usize = 776;
const CREATE_BITSTREAM_BUFFER_BITSTREAMBUFFER: usize = 16;
const REGISTER_RESOURCE_SIZE: usize = 1536;
const REGISTER_RESOURCE_RESOURCETYPE: usize = 4;
const REGISTER_RESOURCE_WIDTH: usize = 8;
const REGISTER_RESOURCE_HEIGHT: usize = 12;
const REGISTER_RESOURCE_RESOURCETOREGISTER: usize = 24;
const REGISTER_RESOURCE_REGISTEREDRESOURCE: usize = 32;
const REGISTER_RESOURCE_BUFFERFORMAT: usize = 40;
const REGISTER_RESOURCE_BUFFERUSAGE: usize = 44;
const MAP_INPUT_RESOURCE_SIZE: usize = 1544;
const MAP_INPUT_RESOURCE_REGISTEREDRESOURCE: usize = 16;
const MAP_INPUT_RESOURCE_MAPPEDRESOURCE: usize = 24;
const MAP_INPUT_RESOURCE_MAPPEDBUFFERFMT: usize = 32;
const PIC_PARAMS_SIZE: usize = 3360;
const PIC_PARAMS_INPUTWIDTH: usize = 4;
const PIC_PARAMS_INPUTHEIGHT: usize = 8;
const PIC_PARAMS_INPUTPITCH: usize = 12;
const PIC_PARAMS_ENCODEPICFLAGS: usize = 16;
const PIC_PARAMS_FRAMEIDX: usize = 20;
const PIC_PARAMS_INPUTTIMESTAMP: usize = 24;
const PIC_PARAMS_INPUTDURATION: usize = 32;
const PIC_PARAMS_INPUTBUFFER: usize = 40;
const PIC_PARAMS_OUTPUTBITSTREAM: usize = 48;
const PIC_PARAMS_BUFFERFMT: usize = 64;
const PIC_PARAMS_PICTURESTRUCT: usize = 68;
const LOCK_BITSTREAM_SIZE: usize = 1544;
const LOCK_BITSTREAM_OUTPUTBITSTREAM: usize = 8;
const LOCK_BITSTREAM_BITSTREAMSIZEINBYTES: usize = 36;
const LOCK_BITSTREAM_OUTPUTTIMESTAMP: usize = 40;
const LOCK_BITSTREAM_BITSTREAMBUFFERPTR: usize = 56;
const LOCK_BITSTREAM_PICTURETYPE: usize = 64;
const SEQUENCE_PARAM_PAYLOAD_SIZE: usize = 1544;
const SEQUENCE_PARAM_PAYLOAD_INBUFFERSIZE: usize = 4;
const SEQUENCE_PARAM_PAYLOAD_SPSPPSBUFFER: usize = 16;
const SEQUENCE_PARAM_PAYLOAD_OUTSPSPPSPAYLOADSIZE: usize = 24;
const VERSION: u32 = 0x0000000c;
const OPEN_ENCODE_SESSION_EX_PARAMS_VER: u32 = 0x7001000c;
const FUNCTION_LIST_VER: u32 = 0x7002000c;
const PRESET_CONFIG_VER: u32 = 0xf004000c;
const CONFIG_VER: u32 = 0xf008000c;
const RC_PARAMS_VER: u32 = 0x7001000c;
const INITIALIZE_PARAMS_VER: u32 = 0xf005000c;
const CREATE_BITSTREAM_BUFFER_VER: u32 = 0x7001000c;
const REGISTER_RESOURCE_VER: u32 = 0x7004000c;
const MAP_INPUT_RESOURCE_VER: u32 = 0x7004000c;
const PIC_PARAMS_VER: u32 = 0xf006000c;
const LOCK_BITSTREAM_VER: u32 = 0x7002000c;
const SEQUENCE_PARAM_PAYLOAD_VER: u32 = 0x7001000c;
const DEVICE_TYPE_DIRECTX: u32 = 0x00000000;
const PARAMS_RC_VBR: u32 = 0x00000001;
const TUNING_INFO_LOW_LATENCY: u32 = 0x00000002;
const BUFFER_FORMAT_NV12: u32 = 0x00000001;
const INPUT_RESOURCE_TYPE_DIRECTX: u32 = 0x00000000;
const INPUT_IMAGE: u32 = 0x00000000;
const PIC_STRUCT_FRAME: u32 = 0x00000001;
const PIC_FLAG_FORCEIDR: u32 = 0x00000002;
const PIC_FLAG_OUTPUT_SPSPPS: u32 = 0x00000004;
const PIC_FLAG_EOS: u32 = 0x00000008;
const PIC_TYPE_IDR: u32 = 0x00000003;
const CODEC_H264_GUID: GUID = GUID::from_values(0x6bc82762, 0x4e63, 0x4ca4, [0xaa, 0x85, 0x1e, 0x50, 0xf3, 0x21, 0xf6, 0xbf]);
const PRESET_P4_GUID: GUID = GUID::from_values(0x90a7b826, 0xdf06, 0x4862, [0xb9, 0xd2, 0xcd, 0x6d, 0x73, 0xa0, 0x86, 0x81]);
const H264_PROFILE_HIGH_GUID: GUID = GUID::from_values(0xe7cbc309, 0x4f7a, 0x4b89, [0xaf, 0x2a, 0xd5, 0x37, 0xc9, 0x2b, 0xe3, 0x10]);

type Status = u32;
type CreateInstance = unsafe extern "system" fn(*mut c_void) -> Status;
type MaxVersion = unsafe extern "system" fn(*mut u32) -> Status;
type OpenSession = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Status;
type PresetConfig = unsafe extern "system" fn(*mut c_void, GUID, GUID, u32, *mut c_void) -> Status;
type WithParams = unsafe extern "system" fn(*mut c_void, *mut c_void) -> Status;
type LastError = unsafe extern "system" fn(*mut c_void) -> *const c_char;
type Destroy = unsafe extern "system" fn(*mut c_void) -> Status;
type Proc = unsafe extern "system" fn() -> isize;

struct Blob(Vec<u64>);

impl Blob {
    fn new(size: usize, version: u32) -> Self {
        let mut blob = Self(vec![0; size.div_ceil(8)]);
        blob.set_u32(0, version);
        blob
    }

    fn at<T>(&self, offset: usize) -> *mut T {
        assert!(offset + size_of::<T>() <= self.0.len() * 8);
        unsafe { self.0.as_ptr().cast::<u8>().add(offset).cast::<T>().cast_mut() }
    }

    fn set<T>(&mut self, offset: usize, value: T) {
        unsafe { self.at::<T>(offset).write_unaligned(value) }
    }

    fn set_u32(&mut self, offset: usize, value: u32) {
        self.set(offset, value);
    }

    fn get<T>(&self, offset: usize) -> T {
        unsafe { self.at::<T>(offset).read_unaligned() }
    }

    fn ptr(&mut self) -> *mut c_void {
        self.0.as_mut_ptr().cast()
    }
}

struct Api {
    initialize: WithParams,
    preset_config: PresetConfig,
    create_bitstream: WithParams,
    destroy_bitstream: WithParams,
    register: WithParams,
    unregister: WithParams,
    map: WithParams,
    unmap: WithParams,
    encode: WithParams,
    lock: WithParams,
    unlock: WithParams,
    sequence_params: WithParams,
    destroy: Destroy,
    last_error: LastError,
}

pub struct Nvenc {
    api: Api,
    encoder: *mut c_void,
    bitstream: *mut c_void,
    registered: Vec<(*mut c_void, *mut c_void)>,
    size: (u32, u32),
    fps: u32,
    bitrate: u32,
    sequence_header: Vec<u8>,
    frame: u32,
    library: HMODULE,
}

unsafe impl Send for Nvenc {}

impl Nvenc {
    pub fn new(device: &ID3D11Device, size: (u32, u32), fps: u32, bitrate: u32) -> Result<Self, String> {
        unsafe {
            let library = LoadLibraryW(w!("nvEncodeAPI64.dll")).map_err(|e| e.to_string())?;
            let opened = Self::open(library, device, size, fps, bitrate);
            if opened.is_err() {
                let _ = FreeLibrary(library);
            }
            opened
        }
    }

    unsafe fn open(library: HMODULE, device: &ID3D11Device, size: (u32, u32), fps: u32, bitrate: u32) -> Result<Self, String> {
        unsafe {
            let max_version: MaxVersion = std::mem::transmute::<Proc, MaxVersion>(GetProcAddress(library, s!("NvEncodeAPIGetMaxSupportedVersion")).ok_or("no NVENC entry point")?);
            let create_instance: CreateInstance = std::mem::transmute::<Proc, CreateInstance>(GetProcAddress(library, s!("NvEncodeAPICreateInstance")).ok_or("no NVENC entry point")?);
            let mut supported = 0;
            check(max_version(&mut supported), "NvEncodeAPIGetMaxSupportedVersion")?;
            if supported < VERSION << 4 {
                return Err(format!("the driver supports NVENC API {}.{}, 12.0 is needed", supported >> 4, supported & 15));
            }
            let mut list = Blob::new(FUNCTION_LIST_SIZE, FUNCTION_LIST_VER);
            check(create_instance(list.ptr()), "NvEncodeAPICreateInstance")?;
            let function = |offset: usize| -> Result<*const c_void, String> {
                let pointer: *const c_void = list.get(offset);
                if pointer.is_null() { Err("NVENC function missing".into()) } else { Ok(pointer) }
            };
            let open_session: OpenSession = std::mem::transmute::<*const c_void, OpenSession>(function(FUNCTION_LIST_NVENCOPENENCODESESSIONEX)?);
            let api = Api {
                initialize: std::mem::transmute::<*const c_void, WithParams>(function(FUNCTION_LIST_NVENCINITIALIZEENCODER)?),
                preset_config: std::mem::transmute::<*const c_void, PresetConfig>(function(FUNCTION_LIST_NVENCGETENCODEPRESETCONFIGEX)?),
                create_bitstream: std::mem::transmute::<*const c_void, WithParams>(function(FUNCTION_LIST_NVENCCREATEBITSTREAMBUFFER)?),
                destroy_bitstream: std::mem::transmute::<*const c_void, WithParams>(function(FUNCTION_LIST_NVENCDESTROYBITSTREAMBUFFER)?),
                register: std::mem::transmute::<*const c_void, WithParams>(function(FUNCTION_LIST_NVENCREGISTERRESOURCE)?),
                unregister: std::mem::transmute::<*const c_void, WithParams>(function(FUNCTION_LIST_NVENCUNREGISTERRESOURCE)?),
                map: std::mem::transmute::<*const c_void, WithParams>(function(FUNCTION_LIST_NVENCMAPINPUTRESOURCE)?),
                unmap: std::mem::transmute::<*const c_void, WithParams>(function(FUNCTION_LIST_NVENCUNMAPINPUTRESOURCE)?),
                encode: std::mem::transmute::<*const c_void, WithParams>(function(FUNCTION_LIST_NVENCENCODEPICTURE)?),
                lock: std::mem::transmute::<*const c_void, WithParams>(function(FUNCTION_LIST_NVENCLOCKBITSTREAM)?),
                unlock: std::mem::transmute::<*const c_void, WithParams>(function(FUNCTION_LIST_NVENCUNLOCKBITSTREAM)?),
                sequence_params: std::mem::transmute::<*const c_void, WithParams>(function(FUNCTION_LIST_NVENCGETSEQUENCEPARAMS)?),
                destroy: std::mem::transmute::<*const c_void, Destroy>(function(FUNCTION_LIST_NVENCDESTROYENCODER)?),
                last_error: std::mem::transmute::<*const c_void, LastError>(function(FUNCTION_LIST_NVENCGETLASTERRORSTRING)?),
            };

            let mut session = Blob::new(OPEN_ENCODE_SESSION_EX_PARAMS_SIZE, OPEN_ENCODE_SESSION_EX_PARAMS_VER);
            session.set_u32(OPEN_ENCODE_SESSION_EX_PARAMS_DEVICETYPE, DEVICE_TYPE_DIRECTX);
            session.set(OPEN_ENCODE_SESSION_EX_PARAMS_DEVICE, device.as_raw());
            session.set_u32(OPEN_ENCODE_SESSION_EX_PARAMS_APIVERSION, VERSION);
            let mut encoder = std::ptr::null_mut();
            check(open_session(session.ptr(), &mut encoder), "nvEncOpenEncodeSessionEx")?;
            let mut nvenc = Self {
                api,
                encoder,
                bitstream: std::ptr::null_mut(),
                registered: Vec::new(),
                size,
                fps,
                bitrate,
                sequence_header: Vec::new(),
                frame: 0,
                library,
            };
            nvenc.initialize()?;
            Ok(nvenc)
        }
    }

    unsafe fn initialize(&mut self) -> Result<(), String> {
        unsafe {
            let mut preset = Blob::new(PRESET_CONFIG_SIZE, PRESET_CONFIG_VER);
            preset.set_u32(PRESET_CONFIG_PRESETCFG + CONFIG_VERSION, CONFIG_VER);
            self.call((self.api.preset_config)(self.encoder, CODEC_H264_GUID, PRESET_P4_GUID, TUNING_INFO_LOW_LATENCY, preset.ptr()), "nvEncGetEncodePresetConfigEx")?;
            let mut config = Blob::new(CONFIG_SIZE, CONFIG_VER);
            std::ptr::copy_nonoverlapping(preset.at::<u8>(PRESET_CONFIG_PRESETCFG), config.at::<u8>(0), CONFIG_SIZE);
            config.set_u32(CONFIG_VERSION, CONFIG_VER);
            config.set_u32(CONFIG_RCPARAMS_VERSION, RC_PARAMS_VER);
            let gop = self.fps * 2;
            config.set(CONFIG_PROFILEGUID, H264_PROFILE_HIGH_GUID);
            config.set_u32(CONFIG_GOPLENGTH, gop);
            config.set_u32(CONFIG_FRAMEINTERVALP, 1);
            config.set_u32(CONFIG_RCPARAMS_RATECONTROLMODE, PARAMS_RC_VBR);
            config.set_u32(CONFIG_RCPARAMS_AVERAGEBITRATE, self.bitrate);
            config.set_u32(CONFIG_RCPARAMS_MAXBITRATE, self.bitrate.saturating_mul(3) / 2);
            config.set_u32(CONFIG_ENCODECODECCONFIG_H264CONFIG_IDRPERIOD, gop);
            config.set_u32(CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_VIDEOSIGNALTYPEPRESENTFLAG, 1);
            config.set_u32(CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_VIDEOFORMAT, 5);
            config.set_u32(CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_VIDEOFULLRANGEFLAG, 0);
            config.set_u32(CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_COLOURDESCRIPTIONPRESENTFLAG, 1);
            config.set_u32(CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_COLOURPRIMARIES, 1);
            config.set_u32(CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_TRANSFERCHARACTERISTICS, 1);
            config.set_u32(CONFIG_ENCODECODECCONFIG_H264CONFIG_H264VUIPARAMETERS_COLOURMATRIX, 1);

            let (width, height) = self.size;
            let mut init = Blob::new(INITIALIZE_PARAMS_SIZE, INITIALIZE_PARAMS_VER);
            init.set(INITIALIZE_PARAMS_ENCODEGUID, CODEC_H264_GUID);
            init.set(INITIALIZE_PARAMS_PRESETGUID, PRESET_P4_GUID);
            init.set_u32(INITIALIZE_PARAMS_ENCODEWIDTH, width);
            init.set_u32(INITIALIZE_PARAMS_ENCODEHEIGHT, height);
            init.set_u32(INITIALIZE_PARAMS_DARWIDTH, width);
            init.set_u32(INITIALIZE_PARAMS_DARHEIGHT, height);
            init.set_u32(INITIALIZE_PARAMS_FRAMERATENUM, self.fps);
            init.set_u32(INITIALIZE_PARAMS_FRAMERATEDEN, 1);
            init.set_u32(INITIALIZE_PARAMS_ENABLEPTD, 1);
            init.set(INITIALIZE_PARAMS_ENCODECONFIG, config.ptr());
            init.set_u32(INITIALIZE_PARAMS_MAXENCODEWIDTH, width);
            init.set_u32(INITIALIZE_PARAMS_MAXENCODEHEIGHT, height);
            init.set_u32(INITIALIZE_PARAMS_TUNINGINFO, TUNING_INFO_LOW_LATENCY);
            self.call((self.api.initialize)(self.encoder, init.ptr()), "nvEncInitializeEncoder")?;

            let mut bitstream = Blob::new(CREATE_BITSTREAM_BUFFER_SIZE, CREATE_BITSTREAM_BUFFER_VER);
            self.call((self.api.create_bitstream)(self.encoder, bitstream.ptr()), "nvEncCreateBitstreamBuffer")?;
            self.bitstream = bitstream.get(CREATE_BITSTREAM_BUFFER_BITSTREAMBUFFER);

            let mut header = vec![0u8; 1024];
            let mut written = 0u32;
            let mut payload = Blob::new(SEQUENCE_PARAM_PAYLOAD_SIZE, SEQUENCE_PARAM_PAYLOAD_VER);
            payload.set_u32(SEQUENCE_PARAM_PAYLOAD_INBUFFERSIZE, header.len() as u32);
            payload.set(SEQUENCE_PARAM_PAYLOAD_SPSPPSBUFFER, header.as_mut_ptr());
            payload.set(SEQUENCE_PARAM_PAYLOAD_OUTSPSPPSPAYLOADSIZE, &raw mut written);
            self.call((self.api.sequence_params)(self.encoder, payload.ptr()), "nvEncGetSequenceParams")?;
            header.truncate(written as usize);
            self.sequence_header = header;
        }
        Ok(())
    }

    fn call(&self, status: Status, what: &str) -> Result<(), String> {
        if status == 0 {
            return Ok(());
        }
        let detail = unsafe { (self.api.last_error)(self.encoder) };
        let detail = if detail.is_null() { String::new() } else { unsafe { CStr::from_ptr(detail) }.to_string_lossy().into_owned() };
        Err(format!("{what} failed ({status}) {detail}").trim_end().to_owned())
    }

    fn registered(&mut self, texture: &ID3D11Texture2D) -> Result<*mut c_void, String> {
        let raw = texture.as_raw();
        if let Some((_, handle)) = self.registered.iter().find(|(t, _)| *t == raw) {
            return Ok(*handle);
        }
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        let mut resource = Blob::new(REGISTER_RESOURCE_SIZE, REGISTER_RESOURCE_VER);
        resource.set_u32(REGISTER_RESOURCE_RESOURCETYPE, INPUT_RESOURCE_TYPE_DIRECTX);
        resource.set_u32(REGISTER_RESOURCE_WIDTH, desc.Width);
        resource.set_u32(REGISTER_RESOURCE_HEIGHT, desc.Height);
        resource.set(REGISTER_RESOURCE_RESOURCETOREGISTER, raw);
        resource.set_u32(REGISTER_RESOURCE_BUFFERFORMAT, BUFFER_FORMAT_NV12);
        resource.set_u32(REGISTER_RESOURCE_BUFFERUSAGE, INPUT_IMAGE);
        self.call(unsafe { (self.api.register)(self.encoder, resource.ptr()) }, "nvEncRegisterResource")?;
        let handle = resource.get(REGISTER_RESOURCE_REGISTEREDRESOURCE);
        self.registered.push((raw, handle));
        Ok(handle)
    }

    pub fn encode(&mut self, texture: &ID3D11Texture2D, time: i64, duration: i64, keyframe: bool) -> Result<Packet, String> {
        let registered = self.registered(texture)?;
        let mut map = Blob::new(MAP_INPUT_RESOURCE_SIZE, MAP_INPUT_RESOURCE_VER);
        map.set(MAP_INPUT_RESOURCE_REGISTEREDRESOURCE, registered);
        self.call(unsafe { (self.api.map)(self.encoder, map.ptr()) }, "nvEncMapInputResource")?;
        let mapped: *mut c_void = map.get(MAP_INPUT_RESOURCE_MAPPEDRESOURCE);
        let encoded = self.encode_mapped(mapped, map.get(MAP_INPUT_RESOURCE_MAPPEDBUFFERFMT), time, duration, keyframe);
        let _ = unsafe { (self.api.unmap)(self.encoder, mapped) };
        encoded
    }

    fn encode_mapped(&mut self, mapped: *mut c_void, format: u32, time: i64, duration: i64, keyframe: bool) -> Result<Packet, String> {
        let (width, height) = self.size;
        let mut picture = Blob::new(PIC_PARAMS_SIZE, PIC_PARAMS_VER);
        picture.set_u32(PIC_PARAMS_INPUTWIDTH, width);
        picture.set_u32(PIC_PARAMS_INPUTHEIGHT, height);
        picture.set_u32(PIC_PARAMS_INPUTPITCH, width);
        picture.set_u32(PIC_PARAMS_ENCODEPICFLAGS, if keyframe { PIC_FLAG_FORCEIDR | PIC_FLAG_OUTPUT_SPSPPS } else { 0 });
        picture.set_u32(PIC_PARAMS_FRAMEIDX, self.frame);
        picture.set(PIC_PARAMS_INPUTTIMESTAMP, time as u64);
        picture.set(PIC_PARAMS_INPUTDURATION, duration as u64);
        picture.set(PIC_PARAMS_INPUTBUFFER, mapped);
        picture.set(PIC_PARAMS_OUTPUTBITSTREAM, self.bitstream);
        picture.set_u32(PIC_PARAMS_BUFFERFMT, format);
        picture.set_u32(PIC_PARAMS_PICTURESTRUCT, PIC_STRUCT_FRAME);
        self.frame = self.frame.wrapping_add(1);
        self.call(unsafe { (self.api.encode)(self.encoder, picture.ptr()) }, "nvEncEncodePicture")?;

        let mut lock = Blob::new(LOCK_BITSTREAM_SIZE, LOCK_BITSTREAM_VER);
        lock.set(LOCK_BITSTREAM_OUTPUTBITSTREAM, self.bitstream);
        self.call(unsafe { (self.api.lock)(self.encoder, lock.ptr()) }, "nvEncLockBitstream")?;
        let bytes: *const u8 = lock.get(LOCK_BITSTREAM_BITSTREAMBUFFERPTR);
        let length: u32 = lock.get(LOCK_BITSTREAM_BITSTREAMSIZEINBYTES);
        let data: Arc<[u8]> = unsafe { std::slice::from_raw_parts(bytes, length as usize) }.into();
        let key = lock.get::<u32>(LOCK_BITSTREAM_PICTURETYPE) == PIC_TYPE_IDR;
        let _ = unsafe { (self.api.unlock)(self.encoder, self.bitstream) };
        Ok(Packet { data, time: lock.get::<u64>(LOCK_BITSTREAM_OUTPUTTIMESTAMP) as i64, duration, key })
    }

    pub fn output_type(&self) -> windows::core::Result<IMFMediaType> {
        let media_type = super::mf::h264_type(self.size, self.fps, self.bitrate)?;
        unsafe { media_type.SetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &self.sequence_header)? };
        Ok(media_type)
    }

    pub fn finish(&mut self) {
        let mut picture = Blob::new(PIC_PARAMS_SIZE, PIC_PARAMS_VER);
        picture.set_u32(PIC_PARAMS_ENCODEPICFLAGS, PIC_FLAG_EOS);
        let _ = unsafe { (self.api.encode)(self.encoder, picture.ptr()) };
    }
}

impl Drop for Nvenc {
    fn drop(&mut self) {
        unsafe {
            for (_, handle) in self.registered.drain(..) {
                let _ = (self.api.unregister)(self.encoder, handle);
            }
            if !self.bitstream.is_null() {
                let _ = (self.api.destroy_bitstream)(self.encoder, self.bitstream);
            }
            let _ = (self.api.destroy)(self.encoder);
            let _ = FreeLibrary(self.library);
        }
    }
}

fn check(status: Status, what: &str) -> Result<(), String> {
    if status == 0 { Ok(()) } else { Err(format!("{what} failed ({status})")) }
}
