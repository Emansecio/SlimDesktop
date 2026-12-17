// Preset "ASCII Aurora": cortinas orbitais de aurora boreal em glifos ASCII luminosos
// (ultravioleta, índigo elétrico, ciano glacial e menta) envolvendo o centro calmo.

vec3 ascii_aurora_palette(float h) {
    vec3 c0 = vec3(0.56, 0.34, 1.00); // ultravioleta
    vec3 c1 = vec3(0.18, 0.60, 1.00); // cobalto elétrico
    vec3 c2 = vec3(0.06, 0.92, 1.00); // ciano glacial
    vec3 c3 = vec3(0.22, 0.98, 0.68); // menta aurora
    vec3 c4 = vec3(0.84, 0.38, 1.00); // orquídea neon
    float f = fract(h) * 5.0;
    if (f < 1.0) return mix(c0, c1, smoothstep(0.0, 1.0, f));
    if (f < 2.0) return mix(c1, c2, smoothstep(0.0, 1.0, f - 1.0));
    if (f < 3.0) return mix(c2, c3, smoothstep(0.0, 1.0, f - 2.0));
    if (f < 4.0) return mix(c3, c4, smoothstep(0.0, 1.0, f - 3.0));
    return mix(c4, c0, smoothstep(0.0, 1.0, f - 4.0));
}

void main() {
    float t = u_time;
    vec2 res = max(u_resolution, vec2(1.0));
    float aspect = res.x / res.y;
    float s = bd_ascii_scale(res);
    vec2 cell_px = bd_ascii_cell_size(res);

    vec2 px = floor(v_uv * res);
    vec2 cid = floor(px / cell_px);
    vec2 local_px = px - cid * cell_px;
    vec2 cell_uv = clamp((cid + 0.5) * cell_px / res, 0.0, 1.0);

    vec2 p = vec2((cell_uv.x - 0.5) * aspect, cell_uv.y - 0.44);
    float r = length(p);
    float ang = atan(p.y, p.x);

    // Espirais orbitais + cortinas ondulantes de aurora com faixas bem definidas.
    float n1 = bd_fbm(vec2(p.x * 2.1 + t * 0.065, p.y * 1.6 - t * 0.045));
    float n2 = bd_fbm(vec2(p.x * 3.4 - t * 0.05, p.y * 2.5 + t * 0.06) + vec2(4.2, 2.8));

    float spiral = ang * 3.0 + r * 11.5 - t * 0.46 + n1 * 3.2;
    float curtain = p.x * 6.4 + sin(p.y * 3.8 - t * 0.28 + n2 * 2.4) * 1.6 - t * 0.26;

    float arc_band = smoothstep(0.22, 0.96, 0.5 + 0.5 * sin(spiral));
    float veil_band = smoothstep(0.24, 0.95, 0.5 + 0.5 * cos(curtain + sin(p.x * 2.2 + t * 0.16)));
    float braid = max(arc_band * 0.88, veil_band * 0.78) * (0.64 + 0.36 * (0.5 + 0.5 * cos(spiral * 0.5 + curtain * 0.6)));
    float rim_lift = mix(0.66, 1.12, smoothstep(0.16, 0.76, r));
    float raw_field = clamp(braid * rim_lift, 0.0, 1.0);

    float center_mask = bd_ascii_center_mask(cell_uv, 0.37, 0.29, 1.32);
    float work_lift = (u_agent_state > 0.5 && u_agent_state < 1.5) ? 1.08 : 1.0;
    float energy = clamp(raw_field * center_mask * work_lift, 0.0, 1.0);

    float rnd = bd_hash21(cid + vec2(7.3, 1.9));
    float tick = floor(t * 2.5 + rnd * 19.0);
    float live_rnd = bd_hash21(cid + vec2(tick * 0.41, 9.7));
    float char_mix = (rnd - 0.5) * 0.34 + (live_rnd - 0.5) * 0.18;
    float level = clamp(energy * 0.92 + char_mix * smoothstep(0.08, 0.70, energy), 0.0, 0.99);

    float edge_keep = mix(step(0.32, rnd), 1.0, smoothstep(0.16, 0.42, energy));
    int gidx = int(clamp(floor(level * 15.99), 0.0, 15.0));
    float visible = smoothstep(0.06, 0.18, energy) * edge_keep;
    float glyph = bd_ascii_glyph(gidx, local_px, s) * visible;

    float hue = (ang / 6.28318 + 0.5) * 0.62 + cell_uv.y * 0.28 + (n1 - 0.5) * 0.32 + 0.10 * sin(spiral * 0.4) + t * 0.022;
    vec3 aurora = ascii_aurora_palette(hue);
    float sparkle_boost = smoothstep(0.68, 0.98, energy) * (0.30 + 0.34 * live_rnd);
    vec3 glyph_col = mix(aurora, vec3(0.90, 0.98, 1.00), sparkle_boost);

    float spark = bd_ascii_spark(cid, cell_uv, local_px, s, t, 41.7);
    vec3 spark_col = ascii_aurora_palette(rnd * 2.9 + t * 0.03);

    // --- Versão escura (abismo azulado + glifos aurora luminosos) ---
    vec3 dark_bg = vec3(0.011, 0.016, 0.028);
    float session_att = mix(1.0, 0.52, u_in_session);
    vec3 dark_col = dark_bg;
    dark_col += aurora * bd_sq(energy) * 0.15 * session_att;
    float lum = (0.36 + 0.64 * smoothstep(0.10, 0.86, energy)) * (0.78 + 0.22 * live_rnd);
    dark_col = mix(dark_col, glyph_col, clamp(glyph * lum * session_att, 0.0, 1.0));
    dark_col += spark_col * spark * 0.95;

    // --- Versão clara (papel azul-gelo + tinta índigo/ciano/menta) ---
    vec3 light_bg = vec3(0.962, 0.972, 0.986);
    vec3 ink = mix(aurora * 0.58, aurora * 0.40, smoothstep(0.25, 0.90, energy));
    vec3 light_col = light_bg;
    light_col = mix(light_col, mix(light_bg, aurora, 0.15), bd_sq(energy) * 0.40 * session_att);
    light_col = mix(light_col, ink, clamp(glyph * (0.30 + 0.58 * energy) * session_att, 0.0, 0.84));
    light_col = mix(light_col, spark_col * 0.62, spark * 0.60);

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
