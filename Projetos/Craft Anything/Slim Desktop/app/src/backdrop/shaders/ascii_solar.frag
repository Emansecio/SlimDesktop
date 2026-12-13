// Preset "ASCII Solar": curvas topográficas térmicas em glifos ASCII incandescentes
// (carmesim, rosa-coral, tangerina, âmbar e ouro) sobre obsidiana quente.

vec3 ascii_solar_palette(float h) {
    vec3 c0 = vec3(0.92, 0.14, 0.46); // carmesim-rosa
    vec3 c1 = vec3(1.00, 0.30, 0.30); // coral vibrante
    vec3 c2 = vec3(1.00, 0.58, 0.14); // tangerina chama
    vec3 c3 = vec3(1.00, 0.86, 0.22); // ouro solar
    vec3 c4 = vec3(0.84, 0.24, 0.78); // magenta profundo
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

    // Elevação térmica orgânica em faixas topográficas fluidas ao redor da clareira.
    float f1 = bd_fbm(vec2(p.x * 1.9 - t * 0.045, p.y * 2.0 + t * 0.08));
    float f2 = bd_fbm(vec2(p.x * 3.3 + t * 0.06, p.y * 2.9 + t * 0.05) + vec2(6.1, 1.3));
    float elev = f1 * 0.62 + f2 * 0.38;

    float ph1 = elev * 16.0 + p.y * 5.2 - p.x * 3.4 + t * 0.46;
    float ph2 = p.y * 7.0 + sin(p.x * 3.2 - t * 0.25) * 1.8 + t * 0.34;

    float ridge = smoothstep(0.22, 0.96, 0.5 + 0.5 * sin(ph1));
    float broad = smoothstep(0.24, 0.95, 0.5 + 0.5 * cos(ph2));
    float braid = max(ridge * 0.88, broad * 0.76) * (0.64 + 0.36 * (0.5 + 0.5 * sin(ph1 * 0.5 - ph2 * 0.6)));
    float perimeter = mix(0.66, 1.12, smoothstep(0.16, 0.78, r));
    float raw_field = clamp(braid * perimeter, 0.0, 1.0);

    float center_mask = bd_ascii_center_mask(cell_uv, 0.38, 0.30, 1.32);
    float work_lift = (u_agent_state > 0.5 && u_agent_state < 1.5) ? 1.08 : 1.0;
    float energy = clamp(raw_field * center_mask * work_lift, 0.0, 1.0);

    float rnd = bd_hash21(cid + vec2(13.1, 4.7));
    float tick = floor(t * 2.2 + rnd * 17.0);
    float live_rnd = bd_hash21(cid + vec2(tick * 0.33, 2.9));
    float char_mix = (rnd - 0.5) * 0.34 + (live_rnd - 0.5) * 0.18;
    float level = clamp(energy * 0.92 + char_mix * smoothstep(0.08, 0.70, energy), 0.0, 0.99);

    float edge_keep = mix(step(0.32, rnd), 1.0, smoothstep(0.16, 0.42, energy));
    int gidx = int(clamp(floor(level * 15.99), 0.0, 15.0));
    float visible = smoothstep(0.06, 0.18, energy) * edge_keep;
    float glyph = bd_ascii_glyph(gidx, local_px, s) * visible;

    float hue = (1.0 - cell_uv.y) * 0.48 + cell_uv.x * 0.34 + (elev - 0.5) * 0.42 + 0.10 * sin(ph1 * 0.4) + t * 0.020;
    vec3 solar = ascii_solar_palette(hue);
    float sparkle_boost = smoothstep(0.68, 0.98, energy) * (0.30 + 0.34 * live_rnd);
    vec3 glyph_col = mix(solar, vec3(1.00, 0.96, 0.80), sparkle_boost);

    float spark = bd_ascii_spark(cid, cell_uv, local_px, s, t, 73.1);
    vec3 spark_col = ascii_solar_palette(rnd * 2.7 + t * 0.03);

    // --- Versão escura (obsidiana quente + glifos incandescentes) ---
    vec3 dark_bg = vec3(0.020, 0.013, 0.016);
    float session_att = mix(1.0, 0.52, u_in_session);
    vec3 dark_col = dark_bg;
    dark_col += solar * bd_sq(energy) * 0.15 * session_att;
    float lum = (0.36 + 0.64 * smoothstep(0.10, 0.86, energy)) * (0.78 + 0.22 * live_rnd);
    dark_col = mix(dark_col, glyph_col, clamp(glyph * lum * session_att, 0.0, 1.0));
    dark_col += spark_col * spark * 0.95;

    // --- Versão clara (papel marfim quente + tinta carmesim/terracota/âmbar) ---
    vec3 light_bg = vec3(0.978, 0.968, 0.958);
    vec3 ink = mix(solar * 0.62, solar * 0.42, smoothstep(0.25, 0.90, energy));
    vec3 light_col = light_bg;
    light_col = mix(light_col, mix(light_bg, solar, 0.15), bd_sq(energy) * 0.40 * session_att);
    light_col = mix(light_col, ink, clamp(glyph * (0.30 + 0.58 * energy) * session_att, 0.0, 0.84));
    light_col = mix(light_col, spark_col * 0.65, spark * 0.60);

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
