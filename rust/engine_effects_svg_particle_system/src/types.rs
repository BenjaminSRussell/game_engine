//! The C structs from `svg_particle_system.h`, with the same layout.

/// `SVGElement` from `editor/importer/svg_importer.h`. The particle system
/// only stores and copies the pointer, so it stays opaque here.
#[repr(C)]
pub struct SVGElement {
    _opaque: [u8; 0],
}

/// `SVGParticleSpawnParams`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SVGParticleSpawnParams {
    /// Spawn position.
    pub x: f32,
    /// Spawn position.
    pub y: f32,
    /// Spawn position.
    pub z: f32,
    /// Base velocity.
    pub velocity_x: f32,
    /// Base velocity.
    pub velocity_y: f32,
    /// Base velocity.
    pub velocity_z: f32,
    /// Random velocity spread.
    pub velocity_spread: f32,
}

/// `SVGParticleEmitterConfig`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SVGParticleEmitterConfig {
    /// Maximum particles in the pool.
    pub max_particles: u32,
    /// Particles per second.
    pub spawn_rate: u32,
    /// Lifetime range.
    pub lifetime_min: f32,
    /// Lifetime range.
    pub lifetime_max: f32,
    /// Scale range.
    pub scale_min: f32,
    /// Scale range.
    pub scale_max: f32,
    /// Initial opacity.
    pub opacity: f32,
    /// Gravity strength.
    pub gravity: f32,
    /// Velocity drag.
    pub drag: f32,
    /// SVG shape to render (not owned).
    pub svg_shape: *mut SVGElement,
    /// Number of SVG elements.
    pub svg_element_count: u32,
}

/// `SVGParticle`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SVGParticle {
    /// Position.
    pub x: f32,
    /// Position.
    pub y: f32,
    /// Position.
    pub z: f32,
    /// Velocity.
    pub vx: f32,
    /// Velocity.
    pub vy: f32,
    /// Velocity.
    pub vz: f32,
    /// Scale.
    pub scale: f32,
    /// Rotation in radians.
    pub rotation: f32,
    /// Age in seconds.
    pub lifetime: f32,
    /// Age at which the particle expires.
    pub max_lifetime: f32,
    /// Current opacity.
    pub opacity: f32,
    /// RGBA colour; `color[3]` is the initial opacity.
    pub color: [f32; 4],
    /// Whether the particle is alive.
    pub active: bool,
}

/// `SVGParticleEmitter`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SVGParticleEmitter {
    /// Configuration, copied in at creation.
    pub config: SVGParticleEmitterConfig,
    /// Particle pool of `config.max_particles` entries (`calloc`).
    pub particles: *mut SVGParticle,
    /// Pool entries handed out so far (never shrinks).
    pub particle_count: u32,
    /// Active particles after the last update or burst.
    pub active_count: u32,
    /// Fractional particles carried to the next update.
    pub emission_accumulator: f32,
    /// Whether `svg_particle_system_update` spawns particles.
    pub is_emitting: bool,
    /// Emitter position.
    pub position: [f32; 3],
}

/// `SVGParticleSystem`.
#[repr(C)]
#[derive(Debug)]
pub struct SVGParticleSystem {
    /// Array of `max_emitters` emitter copies (`calloc`).
    pub emitters: *mut SVGParticleEmitter,
    /// Emitters added so far.
    pub emitter_count: u32,
    /// Capacity of `emitters`.
    pub max_emitters: u32,
    /// Delta time of the last update.
    pub delta_time: f32,
}
