// SPDX-License-Identifier: GPL-3.0-only
//! Minimal valid 1-page PDF generator for `PdfEngine::new_blank`.

/// Builds a valid minimal 1-page US Letter (612 × 792 pt) PDF containing a
/// clean header with `title`, parseable by both `hayro` and `vellum-edit`.
pub fn generate_blank_pdf(title: &str) -> Vec<u8> {
    let clean_title = if title.trim().is_empty() {
        "Untitled PDF"
    } else {
        title.trim()
    };
    let escaped = escape_pdf_string(clean_title);

    // Subtle header rule + title so the blank page is crisp and visually identifiable.
    let content = format!(
        "0.94 0.95 0.97 rg 0 744 612 48 re f\n\
         0.82 0.84 0.88 RG 1 w 48 744 m 564 744 l S\n\
         BT /F2 18 Tf 0.12 0.14 0.18 rg 48 762 Td ({escaped}) Tj ET\n\
         BT /F1 11 Tf 0.45 0.48 0.54 rg 48 720 Td (Blank PDF page — ready for annotations.) Tj ET\n"
    );

    let objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R /F2 5 0 R >> >> /Contents 6 0 R >>".into(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>".into(),
        format!(
            "<< /Length {} >>\nstream\n{content}endstream",
            content.len()
        ),
    ];

    let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::with_capacity(objects.len());
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
    }
    let xref_offset = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn escape_pdf_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            _ => out.push(' '),
        }
    }
    out
}
