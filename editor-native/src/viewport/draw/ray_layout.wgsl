// 主通道和追踪通道使用相同的模型、相机和日照参数。最后一行是两棵树的节点数和分区。
struct Lamp { origin:vec4f, tint:vec4f }
struct Frame { vp:mat4x4f, eye:vec4f, light:vec4f, screen:vec4f, lamps:array<Lamp,4> }
struct Model { world: mat4x4<f32>, normal: mat4x4<f32>, tint: vec4<f32> }
struct PointLight { position_radius: vec4f, color_power: vec4f }
struct Sun { vp: mat4x4<f32>, inverse: mat4x4<f32>, direction: vec4<f32>, points: array<PointLight, 4>, ambient:vec4f, direct:vec4f, fog:vec4f, climate:vec4f, ground:vec4f, weather_origin:vec4f, roof:mat4x4f, mirror:mat4x4f, plane:vec4f, trees:vec4u }
@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var<uniform> obj: Model;
