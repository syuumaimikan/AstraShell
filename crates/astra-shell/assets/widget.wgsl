// AstraShell widget background. Edit and save — the shell recompiles it live.
//
// Provided for you: `u.time`, `u.width`, `u.height`, and `in.uv` in 0..1.
// Only the fragment stage is yours to write.

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let wave = 0.5 + 0.5 * sin(u.time * 0.6 + uv.x * 3.0 + uv.y * 2.0);
    let base = mix(vec3<f32>(0.12, 0.12, 0.18), vec3<f32>(0.20, 0.28, 0.42), wave);
    let vignette = smoothstep(1.2, 0.2, length(uv - vec2<f32>(0.5, 0.5)) * 1.6);
    return vec4<f32>(base * vignette, 0.55);
}
