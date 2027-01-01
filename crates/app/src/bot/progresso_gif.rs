//! Gerador puro em Rust (zero dependencias extras) de barra de progresso animada em GIF89a.
//!
//! Usada no embed efemero do Discord para mostrar carregamento animado ao vivo em cada etapa.

const LARGURA: usize = 440;
const ALTURA: usize = 56;
const NUM_PIXELS: usize = LARGURA * ALTURA;
const NUM_FRAMES_ANIMADOS: usize = 12;
const DELAY_CENTISEG: u16 = 8; // 80 ms/quadro

const TRACK_X0: i32 = 16;
const TRACK_Y0: i32 = 14;
const TRACK_X1: i32 = 356;
const TRACK_Y1: i32 = 42;
const TRACK_RAIO: i32 = 10;

const COR_FUNDO: u8 = 0;
const COR_TRILHA: u8 = 1;
const COR_BORDA: u8 = 2;
const COR_PREENCH: u8 = 3;
const COR_BRILHO_1: u8 = 4;
const COR_BRILHO_2: u8 = 5;
const COR_TEXTO: u8 = 6;
const _COR_SUAVE: u8 = 7;

const PALETA_CARREGANDO: [[u8; 3]; 8] = [
    [0x1E, 0x1F, 0x22], // 0: fundo dark Discord
    [0x2B, 0x2D, 0x31], // 1: trilha
    [0x38, 0x3A, 0x40], // 2: borda
    [0x58, 0x65, 0xF2], // 3: Blurple
    [0x79, 0x83, 0xF5], // 4: brilho suave
    [0xA5, 0xAE, 0xFF], // 5: brilho claro
    [0xF2, 0xF3, 0xF5], // 6: texto branco
    [0x94, 0x9B, 0xA4], // 7: acento discreto
];

const PALETA_CONCLUIDO: [[u8; 3]; 8] = [
    [0x1E, 0x1F, 0x22], // 0: fundo dark Discord
    [0x2B, 0x2D, 0x31], // 1: trilha
    [0x38, 0x3A, 0x40], // 2: borda
    [0x23, 0xA5, 0x5A], // 3: verde Discord
    [0x57, 0xF2, 0x87], // 4: brilho suave
    [0x9A, 0xF7, 0xB8], // 5: brilho claro
    [0xF2, 0xF3, 0xF5], // 6: texto branco
    [0x94, 0x9B, 0xA4], // 7: acento discreto
];

/// Gera um GIF89a animado (`0..=99`) ou verde estatico (`100`) com barra de progresso e percentual.
pub fn gerar_gif_barra_progresso(percentual: u8) -> Vec<u8> {
    let pct = percentual.min(100);
    let paleta = if pct >= 100 {
        &PALETA_CONCLUIDO
    } else {
        &PALETA_CARREGANDO
    };
    let num_quadros = if pct >= 100 { 1 } else { NUM_FRAMES_ANIMADOS };

    let mut out = Vec::with_capacity(if num_quadros == 1 { 4096 } else { 16384 });
    // Cabecalho GIF89a + Logical Screen Descriptor (440x56, GCT 8 cores => packed 0xA2)
    out.extend_from_slice(b"GIF89a");
    out.extend_from_slice(&(LARGURA as u16).to_le_bytes());
    out.extend_from_slice(&(ALTURA as u16).to_le_bytes());
    out.push(0xA2);
    out.push(COR_FUNDO);
    out.push(0x00);

    // Global Color Table (8 * 3 = 24 bytes)
    for rgb in paleta {
        out.extend_from_slice(rgb);
    }

    // Extensao NETSCAPE2.0 para loop infinito em GIFs animados
    if num_quadros > 1 {
        out.extend_from_slice(&[0x21, 0xFF, 0x0B]);
        out.extend_from_slice(b"NETSCAPE2.0");
        out.extend_from_slice(&[0x03, 0x01, 0x00, 0x00, 0x00]);
    }

    let mut frame = vec![COR_FUNDO; NUM_PIXELS];
    let mut tabela = vec![[u16::MAX; 8]; 4096];
    let mut lzw_buf = Vec::with_capacity(4096);

    for q in 0..num_quadros {
        renderizar_quadro(&mut frame, pct, q, num_quadros);

        // Graphic Control Extension
        out.extend_from_slice(&[0x21, 0xF9, 0x04, 0x04]);
        out.extend_from_slice(&DELAY_CENTISEG.to_le_bytes());
        out.extend_from_slice(&[0x00, 0x00]);

        // Image Descriptor (tela cheia 440x56 sem tabela local)
        out.push(0x2C);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(LARGURA as u16).to_le_bytes());
        out.extend_from_slice(&(ALTURA as u16).to_le_bytes());
        out.push(0x00);

        // Dados LZW (min_code_size = 3)
        out.push(0x03);
        lzw_buf.clear();
        codificar_lzw(&frame, &mut tabela, &mut lzw_buf);
        for chunk in lzw_buf.chunks(255) {
            out.push(chunk.len() as u8);
            out.extend_from_slice(chunk);
        }
        out.push(0x00);
    }

    // Trailer GIF
    out.push(0x3B);
    out
}

fn renderizar_quadro(frame: &mut [u8], pct: u8, quadro: usize, total_quadros: usize) {
    frame.fill(COR_FUNDO);

    let in_x0 = TRACK_X0 + 1;
    let in_y0 = TRACK_Y0 + 1;
    let in_x1 = TRACK_X1 - 1;
    let in_y1 = TRACK_Y1 - 1;
    let in_w = in_x1 - in_x0; // 338

    // Trilha arredondada com borda de 1 px
    for y in TRACK_Y0..TRACK_Y1 {
        let row = y as usize * LARGURA;
        for x in TRACK_X0..TRACK_X1 {
            if !dentro_pill(x, y, TRACK_X0, TRACK_Y0, TRACK_X1, TRACK_Y1, TRACK_RAIO) {
                continue;
            }
            let cor = if dentro_pill(x, y, in_x0, in_y0, in_x1, in_y1, TRACK_RAIO - 1) {
                COR_TRILHA
            } else {
                COR_BORDA
            };
            frame[row + x as usize] = cor;
        }
    }

    // Preenchimento + animacao de brilho / indeterminado
    if pct == 0 {
        let seg_w = 96i32;
        let max_offset = in_w - seg_w;
        // Movimento suave ida-e-volta ao longo de `total_quadros`
        let metade = (total_quadros / 2).max(1) as i32;
        let pos_ping = if quadro < total_quadros / 2 {
            quadro as i32
        } else {
            (total_quadros - quadro) as i32
        };
        let seg_x0 = in_x0 + (max_offset * pos_ping) / metade;
        let seg_x1 = seg_x0 + seg_w;
        let centro = (seg_x0 + seg_x1) / 2;

        for y in in_y0..in_y1 {
            let row = y as usize * LARGURA;
            for x in seg_x0..seg_x1 {
                if !dentro_pill(x, y, in_x0, in_y0, in_x1, in_y1, TRACK_RAIO - 1) {
                    continue;
                }
                let dist = (x - centro).abs();
                let cor = if dist < 14 {
                    COR_BRILHO_2
                } else if dist < 30 {
                    COR_BRILHO_1
                } else {
                    COR_PREENCH
                };
                frame[row + x as usize] = cor;
            }
        }
    } else {
        let fill_w = if pct >= 100 {
            in_w
        } else {
            ((in_w * pct as i32) / 100).max(16)
        };
        let fill_x1 = (in_x0 + fill_w).min(in_x1);
        let shimmer_span = fill_w + 56;
        let shimmer_centro = if pct >= 100 {
            -1000 // estatico sem brilho no 100%
        } else {
            in_x0 - 28 + (shimmer_span * quadro as i32) / total_quadros as i32
        };

        for y in in_y0..in_y1 {
            let row = y as usize * LARGURA;
            let incline = (y - in_y0) / 2;
            for x in in_x0..fill_x1 {
                if !dentro_pill(x, y, in_x0, in_y0, in_x1, in_y1, TRACK_RAIO - 1) {
                    continue;
                }
                let dist = (x + incline - shimmer_centro).abs();
                let cor = if dist < 9 {
                    COR_BRILHO_2
                } else if dist < 21 {
                    COR_BRILHO_1
                } else {
                    COR_PREENCH
                };
                frame[row + x as usize] = cor;
            }
        }
    }

    // Texto de percentual alinhado a direita (ex.: "45%", "100%")
    let texto = format!("{pct}%");
    let escala = 2i32;
    let glyph_w = 5 * escala;
    let espaco = 2i32;
    let total_w = texto.len() as i32 * glyph_w + (texto.len() as i32 - 1) * espaco;
    let start_x = 366 + (62 - total_w).max(0) / 2;
    let start_y = (ALTURA as i32 - 7 * escala) / 2;

    let mut cx = start_x;
    for ch in texto.chars() {
        let glifo = glifo_5x7(ch);
        for (gy, linha_bits) in glifo.iter().enumerate() {
            for gx in 0..5 {
                if (linha_bits & (1 << (4 - gx))) == 0 {
                    continue;
                }
                for sy in 0..escala {
                    let py = start_y + gy as i32 * escala + sy;
                    if py < 0 || py >= ALTURA as i32 {
                        continue;
                    }
                    for sx in 0..escala {
                        let px = cx + gx * escala + sx;
                        if px >= 0 && px < LARGURA as i32 {
                            frame[py as usize * LARGURA + px as usize] = COR_TEXTO;
                        }
                    }
                }
            }
        }
        cx += glyph_w + espaco;
    }
}

fn dentro_pill(x: i32, y: i32, x0: i32, y0: i32, x1: i32, y1: i32, r: i32) -> bool {
    if x < x0 || x >= x1 || y < y0 || y >= y1 {
        return false;
    }
    let rx = x1 - 1;
    let by = y1 - 1;
    let dx = if x < x0 + r {
        (x0 + r) - x
    } else if x > rx - r {
        x - (rx - r)
    } else {
        0
    };
    let dy = if y < y0 + r {
        (y0 + r) - y
    } else if y > by - r {
        y - (by - r)
    } else {
        0
    };
    dx * dx + dy * dy <= r * r
}

fn glifo_5x7(ch: char) -> [u8; 7] {
    match ch {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '%' => [0x19, 0x19, 0x02, 0x04, 0x08, 0x13, 0x13],
        _ => [0x00; 7],
    }
}

struct BitWriter<'a> {
    out: &'a mut Vec<u8>,
    acc: u32,
    bits: u8,
}

impl<'a> BitWriter<'a> {
    fn new(out: &'a mut Vec<u8>) -> Self {
        Self {
            out,
            acc: 0,
            bits: 0,
        }
    }

    fn write(&mut self, code: u16, width: u8) {
        self.acc |= (code as u32) << self.bits;
        self.bits += width;
        while self.bits >= 8 {
            self.out.push((self.acc & 0xFF) as u8);
            self.acc >>= 8;
            self.bits -= 8;
        }
    }

    fn flush(self) {
        if self.bits > 0 {
            self.out.push((self.acc & 0xFF) as u8);
        }
    }
}

fn codificar_lzw(pixels: &[u8], tabela: &mut [[u16; 8]], out: &mut Vec<u8>) {
    const CLEAR_CODE: u16 = 8;
    const EOI_CODE: u16 = 9;
    const FIRST_CODE: u16 = 10;
    const MAX_TABLE: usize = 4096;

    for slot in tabela.iter_mut() {
        *slot = [u16::MAX; 8];
    }

    let mut writer = BitWriter::new(out);
    let mut code_size: u8 = 4;
    let mut next_code: u16 = FIRST_CODE;

    writer.write(CLEAR_CODE, code_size);

    let Some((&first, rest)) = pixels.split_first() else {
        writer.write(EOI_CODE, code_size);
        writer.flush();
        return;
    };

    let mut prefix: u16 = (first & 0x07) as u16;
    for &p in rest {
        let k = (p & 0x07) as usize;
        let existente = tabela[prefix as usize][k];
        if existente != u16::MAX {
            prefix = existente;
            continue;
        }

        writer.write(prefix, code_size);
        if (next_code as usize) < MAX_TABLE {
            tabela[prefix as usize][k] = next_code;
            if next_code == (1u16 << code_size) && code_size < 12 {
                code_size += 1;
            }
            next_code += 1;
        } else {
            writer.write(CLEAR_CODE, code_size);
            for slot in tabela.iter_mut().take(MAX_TABLE) {
                *slot = [u16::MAX; 8];
            }
            next_code = FIRST_CODE;
            code_size = 4;
        }
        prefix = k as u16;
    }

    writer.write(prefix, code_size);
    writer.write(EOI_CODE, code_size);
    writer.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    struct BitReader<'a> {
        data: &'a [u8],
        byte_pos: usize,
        bit_pos: u8,
    }

    impl<'a> BitReader<'a> {
        fn new(data: &'a [u8]) -> Self {
            Self {
                data,
                byte_pos: 0,
                bit_pos: 0,
            }
        }

        fn read(&mut self, width: u8) -> Option<u16> {
            let mut val: u32 = 0;
            let mut read = 0u8;
            while read < width {
                let b = *self.data.get(self.byte_pos)?;
                let avail = 8 - self.bit_pos;
                let take = (width - read).min(avail);
                let mask = ((1u16 << take) - 1) as u8;
                val |= (((b >> self.bit_pos) & mask) as u32) << read;
                self.bit_pos += take;
                read += take;
                if self.bit_pos == 8 {
                    self.bit_pos = 0;
                    self.byte_pos += 1;
                }
            }
            Some(val as u16)
        }
    }

    fn decodificar_lzw_gif(min_code_size: u8, dados: &[u8]) -> Vec<u8> {
        let clear = 1u16 << min_code_size;
        let eoi = clear + 1;
        let mut dict: Vec<Vec<u8>> = (0..clear).map(|i| vec![i as u8]).collect();
        dict.push(Vec::new()); // clear
        dict.push(Vec::new()); // eoi

        let mut reader = BitReader::new(dados);
        let mut code_size = min_code_size + 1;
        let mut out = Vec::with_capacity(NUM_PIXELS);
        let mut prev: Option<Vec<u8>> = None;

        while let Some(code) = reader.read(code_size) {
            if code == clear {
                dict.truncate((eoi + 1) as usize);
                code_size = min_code_size + 1;
                prev = None;
                continue;
            }
            if code == eoi {
                break;
            }
            let entry = if (code as usize) < dict.len() {
                dict[code as usize].clone()
            } else if code as usize == dict.len()
                && let Some(p) = &prev
            {
                let mut e = p.clone();
                e.push(p[0]);
                e
            } else {
                panic!("codigo LZW invalido: {code} (dict len={})", dict.len());
            };
            out.extend_from_slice(&entry);
            if let Some(p) = prev
                && dict.len() < 4096
            {
                let mut novo = p;
                novo.push(entry[0]);
                dict.push(novo);
                if dict.len() == (1usize << code_size) && code_size < 12 {
                    code_size += 1;
                }
            }
            prev = Some(entry);
        }
        out
    }

    fn contar_e_validar_quadros_gif(gif: &[u8]) -> usize {
        assert!(gif.starts_with(b"GIF89a"));
        assert_eq!(*gif.last().unwrap(), 0x3B);
        let mut i = 6 + 7 + 24; // header + LSD + GCT
        let mut quadros = 0usize;
        while i < gif.len() {
            match gif[i] {
                0x3B => break,
                0x21 => {
                    i += 2; // introducer + label
                    while gif[i] != 0 {
                        i += 1 + gif[i] as usize;
                    }
                    i += 1;
                }
                0x2C => {
                    let w = u16::from_le_bytes([gif[i + 5], gif[i + 6]]) as usize;
                    let h = u16::from_le_bytes([gif[i + 7], gif[i + 8]]) as usize;
                    assert_eq!((w, h), (LARGURA, ALTURA));
                    i += 10;
                    let min_code_size = gif[i];
                    i += 1;
                    let mut lzw = Vec::new();
                    while gif[i] != 0 {
                        let n = gif[i] as usize;
                        lzw.extend_from_slice(&gif[i + 1..i + 1 + n]);
                        i += 1 + n;
                    }
                    i += 1;
                    let pixels = decodificar_lzw_gif(min_code_size, &lzw);
                    assert_eq!(pixels.len(), NUM_PIXELS);
                    quadros += 1;
                }
                outro => panic!("bloco GIF inesperado 0x{outro:02X} em offset {i}"),
            }
        }
        quadros
    }

    #[test]
    fn gif_barra_progresso_valido_animado_e_leve() {
        let gif0 = gerar_gif_barra_progresso(0);
        assert!(gif0.windows(11).any(|w| w == b"NETSCAPE2.0"));
        assert!(gif0.len() < 32_768, "gif0 grande demais: {}", gif0.len());
        assert_eq!(contar_e_validar_quadros_gif(&gif0), NUM_FRAMES_ANIMADOS);

        let gif45 = gerar_gif_barra_progresso(45);
        assert!(gif45.windows(11).any(|w| w == b"NETSCAPE2.0"));
        assert!(gif45.len() < 32_768, "gif45 grande demais: {}", gif45.len());
        assert_eq!(contar_e_validar_quadros_gif(&gif45), NUM_FRAMES_ANIMADOS);

        let gif100 = gerar_gif_barra_progresso(100);
        assert!(!gif100.windows(11).any(|w| w == b"NETSCAPE2.0"));
        assert!(
            gif100.len() < 32_768,
            "gif100 grande demais: {}",
            gif100.len()
        );
        assert_eq!(contar_e_validar_quadros_gif(&gif100), 1);
    }
}
