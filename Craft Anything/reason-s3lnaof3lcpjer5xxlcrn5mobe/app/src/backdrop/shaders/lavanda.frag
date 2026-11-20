// Preset "Lavanda": névoa orgânica em índigo elétrico, lilás suave e carvão escuro com
// granulação tátil estilo risografia / spray cinematográfico.

void main() {
    vec2 uv = v_uv;
    float t = u_time;

    // Domínio orgânico fluido que move lentamente os campos de cor.
    vec2 q = vec2(
        bd_fbm(uv * 2.1 + vec2(t * 0.035, -t * 0.022)),
        bd_fbm(uv * 2.1 + vec2(5.2 - t * 0.024, 1.3 + t * 0.030))
    );
    vec2 warped = uv + (q - 0.5) * 0.28;

    // Composição inspirada na referência: nuvem lilás luminosa a noroeste, faixa índigo-violeta
    // elétrica atravessando em diagonal, e sombras carvão-profundo à direita e embaixo.
    float d_lilac = length((warped - vec2(0.14, 0.18)) / vec2(0.42, 0.48));
    float d_indigo = length((warped - vec2(0.62, 0.50)) / vec2(0.56, 0.42));
    float d_void_tr = length((warped - vec2(0.88, 0.16)) / vec2(0.36, 0.44));
    float d_void_bl = length((warped - vec2(0.28, 0.84)) / vec2(0.48, 0.44));

    float f_lilac = exp(-d_lilac * d_lilac * 2.1);
    float f_indigo = exp(-d_indigo * d_indigo * 1.9);
    float f_void = clamp(exp(-d_void_tr * d_void_tr * 2.4) + exp(-d_void_bl * d_void_bl * 1.8), 0.0, 1.0);

    // Spray/risograph jitter nas bordas de transição (dá o toque arenoso fiel à referência).
    float spray_a = bd_hash21(floor(gl_FragCoord.xy * 0.9) + vec2(11.3, 27.9)) - 0.5;
    float spray_b = bd_hash21(floor(gl_FragCoord.xy * 0.5) + vec2(43.7, 5.1)) - 0.5;
    float spray = spray_a * 0.18 + spray_b * 0.10;

    float m_indigo = clamp(f_indigo + spray * 0.75, 0.0, 1.0);
    float m_lilac = clamp(f_lilac + spray * 0.85, 0.0, 1.0);
    float m_void = clamp(f_void - spray * 0.45, 0.0, 1.0);

    // --- Versão escura (índigo elétrico + névoa lilás + carvão texturizado) ---
    vec3 dark_col = vec3(0.085, 0.088, 0.125);
    dark_col = mix(dark_col, vec3(0.29, 0.30, 0.78), m_indigo * 0.86);
    // Lilás controlado para manter ótima legibilidade do texto branco.
    dark_col = mix(dark_col, vec3(0.64, 0.56, 0.86), m_lilac * 0.62);
    dark_col = mix(dark_col, vec3(0.055, 0.058, 0.082), m_void * 0.82);

    // Granulação de risografia pronunciada (assinatura tátil da imagem).
    float grain_fine = bd_hash21(gl_FragCoord.xy + vec2(19.1, 71.3)) - 0.5;
    float grain_med = bd_hash21(floor(gl_FragCoord.xy * 0.65) + vec2(3.7, 41.9)) - 0.5;
    dark_col += (grain_fine * 0.075 + grain_med * 0.045);
    dark_col = clamp(dark_col, 0.0, 1.0);

    // --- Versão clara (papel lilás com spray índigo-lavanda) ---
    vec3 light_col = vec3(0.955, 0.952, 0.978);
    light_col = mix(light_col, vec3(0.76, 0.77, 0.96), m_indigo * 0.68);
    light_col = mix(light_col, vec3(0.86, 0.80, 0.97), m_lilac * 0.55);
    light_col = mix(light_col, vec3(0.89, 0.90, 0.94), m_void * 0.32);
    light_col += (grain_fine * 0.032 + grain_med * 0.018);
    light_col = clamp(light_col, 0.0, 1.0);

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
