// Preset "ASCII Espectro": matriz monoespaçada de glifos ASCII pulsando em faixas
// prismáticas de plasma (magenta, violeta, ciano, esmeralda e ouro) sobre preto puro,
// com clareira central calma e faíscas coloridas atrás do composer.

vec3 ascii_espectro_palette(float h) {
    vec3 c0 = vec3(1.00, 0.22, 0.84); // magenta neon
    vec3 c1 = vec3(0.58, 0.36, 1.00); // violeta elétrico
    vec3 c2 = vec3(0.08, 0.90, 1.00); // ciano vivo
    vec3 c3 = vec3(0.24, 0.98, 0.50); // esmeralda/lima
    vec3 c4 = vec3(1.00, 0.86, 0.18); // ouro solar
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

    // Múltiplas faixas ondulantes entrelaçadas contornando os 4 lados da janela (como na referência).
    float warp = bd_fbm(p * 1.9 + vec2(t * 0.08, -t * 0.06));
    float warp2 = bd_fbm(p * 3.2 - vec2(t * 0.055, t * 0.07) + vec2(3.7, 1.9));

    float ph1 = r * 14.5 + sin(p.x * 3.1 - p.y * 2.5 + t * 0.24) * 1.8 + warp * 3.4 - t * 0.52;
    float ph2 = (p.x * 5.6 - p.y * 4.4) + cos(p.y * 3.2 + p.x * 2.1 - t * 0.21) * 1.7 + warp2 * 2.8 + t * 0.38;

    // Cristas nítidas separadas por vales escuros profundos (striated plasma ribbons).
    float r1 = smoothstep(0.22, 0.96, 0.5 + 0.5 * sin(ph1));
    float r2 = smoothstep(0.26, 0.96, 0.5 + 0.5 * cos(ph2));
    float braid = max(r1 * 0.88, r2 * 0.78) * (0.64 + 0.36 * (0.5 + 0.5 * sin(ph1 * 0.5 - ph2 * 0.7)));
    float perimeter = mix(0.68, 1.12, smoothstep(0.16, 0.78, r));
    float raw_field = clamp(braid * perimeter, 0.0, 1.0);

    float center_mask = bd_ascii_center_mask(cell_uv, 0.38, 0.30, 1.32);
    float work_lift = (u_agent_state > 0.5 && u_agent_state < 1.5) ? 1.08 : 1.0;
    float energy = clamp(raw_field * center_mask * work_lift, 0.0, 1.0);

    // Textura orgânica por caractere: mistura glifos variados (@ # % * + = / : .) sem blocos rígidos.
    float rnd = bd_hash21(cid);
    float tick = floor(t * 2.4 + rnd * 19.0);
    float live_rnd = bd_hash21(cid + vec2(tick * 0.37, 5.1));
    float char_mix = (rnd - 0.5) * 0.34 + (live_rnd - 0.5) * 0.18;
    float level = clamp(energy * 0.92 + char_mix * smoothstep(0.08, 0.70, energy), 0.0, 0.99);

    // Pequeno desbaste orgânico nas bordas das ondas para pontuação cintilante.
    float edge_keep = mix(step(0.32, rnd), 1.0, smoothstep(0.16, 0.42, energy));
    int gidx = int(clamp(floor(level * 15.99), 0.0, 15.0));
    float visible = smoothstep(0.06, 0.18, energy) * edge_keep;
    float glyph = bd_ascii_glyph(gidx, local_px, s) * visible;

    // Geografia cromática fiel à referência: magenta/violeta à esquerda -> ciano no centro-alto -> lima/ouro à direita.
    float hue = cell_uv.x * 0.78 + cell_uv.y * 0.18 + (warp - 0.5) * 0.30 + 0.11 * sin(ph1 * 0.45) + t * 0.025;
    vec3 prism = ascii_espectro_palette(hue);
    // Brilho cintilante nos glifos mais intensos (toque sutil quase branco nas cristas).
    float sparkle_boost = smoothstep(0.68, 0.98, energy) * (0.28 + 0.32 * live_rnd);
    vec3 glyph_col = mix(prism, vec3(0.96, 0.99, 1.00), sparkle_boost);

    // Faíscas sutis acima do bloco central.
    float spark = bd_ascii_spark(cid, cell_uv, local_px, s, t, 19.3);
    vec3 spark_col = ascii_espectro_palette(rnd * 3.7 + t * 0.04);

    // --- Versão escura (preto OLED + caracteres neon vibrantes + aura discreta) ---
    vec3 dark_bg = vec3(0.012, 0.013, 0.020);
    float session_att = mix(1.0, 0.52, u_in_session);
    vec3 dark_col = dark_bg;
    dark_col += prism * bd_sq(energy) * 0.14 * session_att;
    float lum = (0.36 + 0.64 * smoothstep(0.10, 0.86, energy)) * (0.78 + 0.22 * live_rnd);
    dark_col = mix(dark_col, glyph_col, clamp(glyph * lum * session_att, 0.0, 1.0));
    dark_col += spark_col * spark * 0.95;

    // --- Versão clara (papel limpo + tinta prismática editorial) ---
    vec3 light_bg = vec3(0.966, 0.970, 0.982);
    vec3 ink = mix(prism * 0.60, prism * 0.42, smoothstep(0.25, 0.90, energy));
    vec3 light_col = light_bg;
    light_col = mix(light_col, mix(light_bg, prism, 0.15), bd_sq(energy) * 0.40 * session_att);
    light_col = mix(light_col, ink, clamp(glyph * (0.30 + 0.58 * energy) * session_att, 0.0, 0.84));
    light_col = mix(light_col, spark_col * 0.65, spark * 0.60);

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
