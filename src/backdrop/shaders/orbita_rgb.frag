// Preset "Órbita RGB": horizonte planetário com dithering Bayer / subpixel RGB grosso
// sobre vácuo negro pontilhado em vermelho, verde e azul.

float orbita_bayer4(vec2 cell) {
    vec2 c = mod(floor(cell), 4.0);
    int idx = int(c.x) + int(c.y) * 4;
    if (idx == 0)  return 0.0 / 16.0;
    if (idx == 1)  return 8.0 / 16.0;
    if (idx == 2)  return 2.0 / 16.0;
    if (idx == 3)  return 10.0 / 16.0;
    if (idx == 4)  return 12.0 / 16.0;
    if (idx == 5)  return 4.0 / 16.0;
    if (idx == 6)  return 14.0 / 16.0;
    if (idx == 7)  return 6.0 / 16.0;
    if (idx == 8)  return 3.0 / 16.0;
    if (idx == 9)  return 11.0 / 16.0;
    if (idx == 10) return 1.0 / 16.0;
    if (idx == 11) return 9.0 / 16.0;
    if (idx == 12) return 15.0 / 16.0;
    if (idx == 13) return 7.0 / 16.0;
    if (idx == 14) return 13.0 / 16.0;
    return 5.0 / 16.0;
}

void main() {
    vec2 uv = v_uv;
    float t = u_time;

    // Célula de dither bem definida, escalando entre miniaturas FBO e tela cheia desktop.
    float cell_px = mix(1.8, 3.0, smoothstep(220.0, 900.0, u_resolution.y));
    vec2 cell = floor(gl_FragCoord.xy / cell_px);
    vec2 snap_uv = (cell + 0.5) * cell_px / max(u_resolution, vec2(1.0));
    // Em OpenGL gl_FragCoord.y cresce de baixo para cima; v_uv.y cresce de cima para baixo.
    float x = uv.x;
    float y = snap_uv.y;
    // Arco planetário diagonal cruzando o canto superior direito até a direita média.
    float curve_y = 0.08 + 0.44 * pow(clamp(x, 0.0, 1.2), 1.32) + 0.012 * sin(t * 0.25 + x * 2.2);
    float d = uv.y - curve_y;

    // Gradiente contínuo do limbo orbital (topo azul elétrico -> faixa âmbar/carmesim -> vazio pontilhado).
    vec3 sky_blue = mix(vec3(0.03, 0.14, 0.34), vec3(0.08, 0.46, 0.78), smoothstep(-0.28, -0.04, d));
    float blue_band = smoothstep(0.03, -0.18, d);
    float ember_rim = exp(-pow((d - 0.025) / 0.068, 2.0));
    float ember_tail = exp(-max(d - 0.01, 0.0) * 6.5) * smoothstep(-0.02, 0.05, d);

    vec3 glow = vec3(0.0);
    glow += sky_blue * blue_band * 0.85;
    glow += vec3(0.96, 0.48, 0.12) * ember_rim * 0.92;
    glow += vec3(0.72, 0.16, 0.05) * ember_tail * 0.55;

    // Salpico residual de fósforo RGB escuro espalhado pelo vazio negro (como na referência).
    float n_bg = bd_fbm(uv * vec2(3.6, 2.8) + vec2(t * 0.02, -t * 0.015));
    float dust = clamp(0.11 * n_bg + 0.06 * exp(-max(d, 0.0) * 2.1), 0.0, 0.28);
    glow += vec3(0.10, 0.12, 0.11) * dust * step(0.02, d);

    glow *= mix(1.0, 0.76, u_in_session);

    // Dither ordenado por subcanal RGB (cada canal usa um deslocamento diferente na matriz 4x4),
    // reproduzindo os pontinhos individuais vermelhos, verdes e azuis sobre preto profundo.
    float br = orbita_bayer4(cell);
    float bg = orbita_bayer4(cell + vec2(1.0, 2.0));
    float bb = orbita_bayer4(cell + vec2(2.0, 1.0));
    float jitter = (bd_hash21(cell + floor(t * 0.4) * 0.0) - 0.5) * 0.16;

    vec3 thresh = clamp(vec3(br, bg, bb) + jitter, 0.02, 0.98);
    // Quantização em poucos níveis nítidos + pontos isolados nas sombras.
    vec3 stepped = floor(glow * 3.0 + thresh) / 3.0;
    vec3 sparkle_mask = step(thresh * 0.92, glow * 2.1);
    vec3 dark_col = max(stepped, sparkle_mask * vec3(0.28, 0.30, 0.34) * smoothstep(0.015, 0.18, dot(glow, vec3(0.33))));
    dark_col = clamp(dark_col, vec3(0.012, 0.013, 0.016), vec3(0.95));

    // Versão clara: papel mineral com matriz orbital pastel-cobalto e terracota.
    vec3 light_col = vec3(0.968, 0.971, 0.978);
    light_col = mix(light_col, vec3(0.74, 0.86, 0.96), clamp(blue_band * 0.65, 0.0, 1.0));
    light_col = mix(light_col, vec3(0.96, 0.78, 0.68), clamp(ember_rim * 0.58, 0.0, 1.0));
    vec3 dither_dots = step(thresh, glow * 0.95);
    light_col = mix(light_col, vec3(0.22, 0.38, 0.58), clamp(dot(dither_dots, vec3(0.25)) * 0.14, 0.0, 0.25));

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
