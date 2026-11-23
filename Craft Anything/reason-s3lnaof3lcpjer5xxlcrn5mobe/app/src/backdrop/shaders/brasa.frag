// Preset "Brasa": malha halftone uniforme revelando transição atmosférica de índigo
// noturno para violeta e brasa laranja-carmesim incandescente.

void main() {
    vec2 uv = v_uv;
    float aspect = u_resolution.x / max(u_resolution.y, 1.0);
    float t = u_time;

    // Grade quadrada uniforme bem definida.
    float cols = mix(64.0, 128.0, smoothstep(220.0, 900.0, u_resolution.y));
    vec2 grid = vec2(uv.x * cols * aspect, uv.y * cols);
    vec2 cid = floor(grid);
    vec2 cuv = fract(grid) - 0.5;
    vec2 cell_uv = vec2((cid.x + 0.5) / (cols * aspect), (cid.y + 0.5) / cols);

    // Aura lenta sob a grade de pontos.
    float breath = 0.035 * sin(t * 0.22);
    vec2 ember_c = vec2(0.84 + breath, 0.68 - breath * 0.6);
    vec2 plum_c  = vec2(0.22, 0.78);
    vec2 navy_c  = vec2(0.34, 0.44);

    float w_ember = exp(-dot((cell_uv - ember_c) / vec2(0.46, 0.44), (cell_uv - ember_c) / vec2(0.46, 0.44)));
    float w_plum  = exp(-dot((cell_uv - plum_c)  / vec2(0.44, 0.40), (cell_uv - plum_c)  / vec2(0.44, 0.40)));
    float w_navy  = exp(-dot((cell_uv - navy_c)  / vec2(0.48, 0.36), (cell_uv - navy_c)  / vec2(0.48, 0.36)));

    // Topo calmo em preto/índigo abissal descendo para a luminosidade da brasa.
    float vert = smoothstep(0.05, 0.92, cell_uv.y);

    // Raio dos pontos constante mas sutilmente reforçado nas áreas luminosas.
    float energy = clamp(vert * 0.52 + w_ember * 0.70 + w_plum * 0.34 + w_navy * 0.26, 0.08, 1.0);
    float radius = mix(0.23, 0.34, energy);
    float aa = 1.1 / max(u_resolution.y / cols, 6.0);
    float dot_mask = 1.0 - smoothstep(radius - aa, radius + aa, length(cuv));

    // --- Versão escura (fiel à referência) ---
    vec3 void_col = vec3(0.015, 0.016, 0.028);
    vec3 tint_dark = vec3(0.08, 0.11, 0.24);
    tint_dark = mix(tint_dark, vec3(0.14, 0.22, 0.44), clamp(w_navy * 0.85, 0.0, 1.0));
    tint_dark = mix(tint_dark, vec3(0.46, 0.12, 0.34), clamp(w_plum * 0.82, 0.0, 1.0));
    tint_dark = mix(tint_dark, vec3(0.88, 0.24, 0.07), clamp(w_ember * 0.86, 0.0, 1.0));
    tint_dark = mix(tint_dark, vec3(0.98, 0.44, 0.12), clamp(pow(w_ember, 2.2) * 0.78, 0.0, 1.0));
    tint_dark *= smoothstep(0.02, 0.65, cell_uv.y + cell_uv.x * 0.28);

    float dot_vis = dot_mask * mix(0.92, 0.62, u_in_session);
    vec3 dark_col = mix(void_col, tint_dark, dot_vis);

    // --- Versão clara (papel mineral com malha índigo-púrpura-coral) ---
    vec3 paper = vec3(0.968, 0.966, 0.974);
    vec3 tint_light = mix(vec3(0.68, 0.73, 0.86), vec3(0.62, 0.42, 0.64), clamp(w_plum * 0.75, 0.0, 1.0));
    tint_light = mix(tint_light, vec3(0.90, 0.42, 0.24), clamp(w_ember * 0.82, 0.0, 1.0));
    vec3 light_col = mix(paper, tint_light, dot_mask * clamp(energy * 0.58, 0.10, 0.62));

    BACKDROP_OUT = bd_finalize(dark_col, light_col);
}
