//! What the card is spoken to by. The engine speaks OpenGL, which the drivers of
//! Windows have, and a Mac's; an iPad has none, and there the same words are for
//! Metal (metal.rs); Android's is OpenGL ES, which has most of them (es.rs). On a Mac
//! any will do: so what the one draws can be held to what the others do, on one card.

#[cfg(any(target_vendor = "apple", target_os = "android"))]
use wavy_core::shader::teller::Row;

pub(crate) enum Gl {
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    OpenGl(glow::Context),
    #[cfg(target_vendor = "apple")]
    Metal(crate::metal::Metal),
    #[cfg(any(target_os = "android", target_os = "macos"))]
    Es(crate::es::Es),
}

/// What the tables of the engine's own shaders hold (stage.rs), where that is to be told:
/// the rest are fours of floats.
#[cfg(any(target_vendor = "apple", target_os = "android"))]
pub(crate) fn rows(name: &str) -> Option<Row> {
    Some(match name {
        "spots" => Row::TwoWhole,
        "flatMaps" => Row::FourWhole,
        "solidMaps" => Row::One,
        _ => Row::Four,
    })
}

macro_rules! words {
    ($($(#[$when:meta])* $name:ident($($a:ident: $t:ty),*) $(-> $gives:ty)?;)*) => {
        #[allow(clippy::too_many_arguments)]
        impl Gl {
            $(
                $(#[$when])*
                /// # Safety
                /// As the OpenGL call of this name: on the thread its context is current on.
                #[inline]
                pub(crate) unsafe fn $name(&self, $($a: $t),*) $(-> $gives)? {
                    match self {
                        #[cfg(not(any(target_os = "ios", target_os = "android")))]
                        Gl::OpenGl(gl) => unsafe { glow::HasContext::$name(gl, $($a),*) },
                        #[cfg(target_vendor = "apple")]
                        Gl::Metal(metal) => unsafe { metal.$name($($a),*) },
                        #[cfg(any(target_os = "android", target_os = "macos"))]
                        Gl::Es(es) => unsafe {
                            #[allow(unused_imports)]
                            use glow::HasContext as _;
                            es.$name($($a),*)
                        },
                    }
                }
            )*
        }
    };
}

type Place<'a> = Option<&'a glow::UniformLocation>;

words! {
    // Programs.
    create_shader(kind: u32) -> Result<glow::Shader, String>;
    shader_source(shader: glow::Shader, text: &str);
    compile_shader(shader: glow::Shader);
    get_shader_compile_status(shader: glow::Shader) -> bool;
    get_shader_info_log(shader: glow::Shader) -> String;
    delete_shader(shader: glow::Shader);
    create_program() -> Result<glow::Program, String>;
    attach_shader(program: glow::Program, shader: glow::Shader);
    link_program(program: glow::Program);
    get_program_link_status(program: glow::Program) -> bool;
    get_program_info_log(program: glow::Program) -> String;
    delete_program(program: glow::Program);
    use_program(program: Option<glow::Program>);
    // What they are told.
    get_uniform_location(program: glow::Program, name: &str) -> Option<glow::UniformLocation>;
    get_uniform_block_index(program: glow::Program, name: &str) -> Option<u32>;
    uniform_block_binding(program: glow::Program, index: u32, binding: u32);
    uniform_1_i32(at: Place<'_>, x: i32);
    uniform_2_i32(at: Place<'_>, x: i32, y: i32);
    uniform_4_i32(at: Place<'_>, x: i32, y: i32, z: i32, w: i32);
    uniform_1_f32(at: Place<'_>, x: f32);
    uniform_2_f32(at: Place<'_>, x: f32, y: f32);
    uniform_4_f32(at: Place<'_>, x: f32, y: f32, z: f32, w: f32);
    uniform_1_f32_slice(at: Place<'_>, v: &[f32]);
    // Textures.
    create_texture() -> Result<glow::Texture, String>;
    delete_texture(texture: glow::Texture);
    active_texture(unit: u32);
    bind_texture(target: u32, texture: Option<glow::Texture>);
    tex_parameter_i32(target: u32, what: u32, how: i32);
    tex_storage_2d(target: u32, levels: i32, inner: u32, width: i32, height: i32);
    tex_image_2d(target: u32, level: i32, inner: i32, width: i32, height: i32, border: i32, layout: u32, channel: u32, pixels: glow::PixelUnpackData<'_>);
    tex_sub_image_2d(target: u32, level: i32, x: i32, y: i32, width: i32, height: i32, layout: u32, channel: u32, pixels: glow::PixelUnpackData<'_>);
    copy_tex_sub_image_2d(target: u32, level: i32, to_x: i32, to_y: i32, x: i32, y: i32, width: i32, height: i32);
    tex_buffer(target: u32, inner: u32, buffer: Option<glow::Buffer>);
    bind_image_texture(unit: u32, texture: Option<glow::Texture>, level: i32, layered: bool, layer: i32, access: u32, inner: u32);
    pixel_store_i32(what: u32, how: i32);
    // Buffers.
    create_buffer() -> Result<glow::Buffer, String>;
    delete_buffer(buffer: glow::Buffer);
    bind_buffer(target: u32, buffer: Option<glow::Buffer>);
    bind_buffer_range(target: u32, index: u32, buffer: Option<glow::Buffer>, from: i32, bytes: i32);
    buffer_data_size(target: u32, bytes: i32, usage: u32);
    buffer_data_u8_slice(target: u32, data: &[u8], usage: u32);
    map_buffer_range(target: u32, from: i32, bytes: i32, access: u32) -> *mut u8;
    unmap_buffer(target: u32);
    create_vertex_array() -> Result<glow::VertexArray, String>;
    bind_vertex_array(array: Option<glow::VertexArray>);
    // Drawing.
    create_framebuffer() -> Result<glow::Framebuffer, String>;
    #[cfg(test)]
    delete_framebuffer(framebuffer: glow::Framebuffer);
    bind_framebuffer(target: u32, framebuffer: Option<glow::Framebuffer>);
    framebuffer_texture_2d(target: u32, attachment: u32, texture_target: u32, texture: Option<glow::Texture>, level: i32);
    check_framebuffer_status(target: u32) -> u32;
    read_pixels(x: i32, y: i32, width: i32, height: i32, layout: u32, channel: u32, pixels: glow::PixelPackData<'_>);
    enable(what: u32);
    disable(what: u32);
    viewport(x: i32, y: i32, width: i32, height: i32);
    scissor(x: i32, y: i32, width: i32, height: i32);
    blend_equation(how: u32);
    blend_func_separate(ours: u32, theirs: u32, our_alpha: u32, their_alpha: u32);
    clear_color(red: f32, green: f32, blue: f32, alpha: f32);
    clear(what: u32);
    draw_arrays(kind: u32, first: i32, count: i32);
    draw_arrays_instanced(kind: u32, first: i32, count: i32, many: i32);
    dispatch_compute(x: u32, y: u32, z: u32);
    memory_barrier(what: u32);
    // What has been done, and when.
    flush();
    finish();
    fence_sync(what: u32, flags: u32) -> Result<glow::Fence, String>;
    client_wait_sync(fence: glow::Fence, flags: u32, nanoseconds: i32) -> u32;
    get_sync_status(fence: glow::Fence) -> u32;
    delete_sync(fence: glow::Fence);
    create_query() -> Result<glow::Query, String>;
    begin_query(what: u32, query: glow::Query);
    end_query(what: u32);
    query_counter(query: glow::Query, what: u32);
    get_query_parameter_u32(query: glow::Query, what: u32) -> u32;
    get_query_parameter_u64(query: glow::Query, what: u32) -> u64;
    get_error() -> u32;
    // What it is.
    get_parameter_i32(what: u32) -> i32;
    get_parameter_i32_slice(what: u32, out: &mut [i32]);
    get_parameter_string(what: u32) -> String;
}

/// Whether the card is taken for a phone's that does less than most (WAVY_FLO_LESS set): to
/// see here that what is drawn by it all the same is no other.
fn less() -> bool {
    std::env::var_os("WAVY_FLO_LESS").is_some()
}

impl Gl {
    pub(crate) fn version(&self) -> &glow::Version {
        match self {
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            Gl::OpenGl(gl) => glow::HasContext::version(gl),
            #[cfg(target_vendor = "apple")]
            Gl::Metal(metal) => metal.version(),
            #[cfg(any(target_os = "android", target_os = "macos"))]
            Gl::Es(es) => glow::HasContext::version(&**es),
        }
    }

    /// Whether a texture's size may be settled as it is made (OpenGL 4.2, all of OpenGL ES 3).
    pub(crate) fn settles(&self) -> bool {
        let version = self.version();
        version.is_embedded || (version.major, version.minor) >= (4, 2)
    }

    /// Whether a pixel may be blended by a second colour of it: OpenGL ES has none.
    pub(crate) fn blends_by_two(&self) -> bool {
        !self.version().is_embedded && !less()
    }

    /// Whether what is drawn into a picture of whole floats is added to what is there: not
    /// by every phone's.
    pub(crate) fn adds_floats(&self) -> bool {
        match self {
            _ if less() => false,
            #[cfg(any(target_os = "android", target_os = "macos"))]
            Gl::Es(es) => es.adds_floats(),
            #[allow(unreachable_patterns)]
            _ => true,
        }
    }

    /// Whether the card tells the time by itself: where it does not it is waited for
    /// wherever a clock is read, so that is best done seldom.
    pub(crate) fn has_a_clock(&self) -> bool {
        match self {
            #[cfg(any(target_os = "android", target_os = "macos"))]
            Gl::Es(es) => es.has_a_clock(),
            #[allow(unreachable_patterns)]
            _ => true,
        }
    }

    /// A program made ready to draw into textures of these kinds with nothing beneath
    /// what it draws: an OpenGL driver sees to that when it is used, and says nothing.
    ///
    /// # Safety
    /// As the rest.
    #[allow(unused_variables)]
    pub(crate) unsafe fn ready(&self, program: glow::Program, kinds: &[u32]) -> Result<(), String> {
        match self {
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            Gl::OpenGl(_) => Ok(()),
            #[cfg(target_vendor = "apple")]
            Gl::Metal(metal) => metal.ready(program, kinds),
            #[cfg(any(target_os = "android", target_os = "macos"))]
            Gl::Es(_) => Ok(()),
        }
    }

    /// Until something else is bound to be drawn into, no more of what is than so many pixels
    /// across and down is drawn into, from its first on, and what lies past them need not
    /// stay as it was. A card that goes over a picture tile by tile, as Apple's do, fetches
    /// and writes all of it otherwise, however little of it is used: a picture as large as
    /// the largest there has been is made use of for the smallest too.
    ///
    /// # Safety
    /// As the rest.
    #[allow(unused_variables)]
    pub(crate) unsafe fn only(&self, width: i32, height: i32) {
        match self {
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            Gl::OpenGl(_) => {}
            #[cfg(target_vendor = "apple")]
            Gl::Metal(metal) => unsafe { metal.only(width, height) },
            #[cfg(any(target_os = "android", target_os = "macos"))]
            Gl::Es(es) => es.only(width, height),
        }
    }

    /// Nothing has been asked for a while: what is kept to be used again let go.
    ///
    /// # Safety
    /// As the rest.
    pub(crate) unsafe fn rest(&self) {
        match self {
            #[cfg(target_vendor = "apple")]
            Gl::Metal(metal) => metal.rest(),
            #[cfg(any(target_os = "android", target_os = "macos"))]
            Gl::Es(es) => unsafe { es.rest() },
            #[allow(unreachable_patterns)]
            _ => {}
        }
    }

    /// Why the card did not do what it was asked, where it says so when it is done, and has
    /// not been asked since: nothing it has drawn till now is to be trusted. What is asked
    /// of it from here on is, if it is made of nothing that was there. (An OpenGL driver
    /// has the card begin again by itself, or ends with it.)
    pub(crate) fn failed(&self) -> Option<String> {
        match self {
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            Gl::OpenGl(_) => None,
            #[cfg(target_vendor = "apple")]
            Gl::Metal(metal) => metal.failed(),
            #[cfg(any(target_os = "android", target_os = "macos"))]
            Gl::Es(_) => None,
        }
    }

    /// How many bytes more of the computer's memory the card had best be asked to hold,
    /// where whoever speaks for it says so.
    pub(crate) fn has_room(&self) -> Option<usize> {
        match self {
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            Gl::OpenGl(_) => None,
            #[cfg(target_vendor = "apple")]
            Gl::Metal(metal) => metal.has_room(),
            #[cfg(any(target_os = "android", target_os = "macos"))]
            Gl::Es(_) => None,
        }
    }
}
