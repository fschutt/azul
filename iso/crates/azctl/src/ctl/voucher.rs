//! `azctl voucher issue` (D57): voucher codes for cash by post, stored as hashes in `vouchers` (never
//! the code, the buyer or a time) and printed as a PDF of QR codes. The PDF is written by hand (text +
//! filled rectangles), so no PDF library is needed.

use std::fmt::Write as _;

use azlin_proto::args;
use azlin_proto::voucher;

use super::control::Ctl;

pub struct IssueOpts {
    pub tier: Option<String>,
    pub months: i64,
    pub value_cents: i64,
    pub count: u32,
    pub channel: String,
    pub pdf: Option<String>,
}

pub struct Issued {
    pub codes: Vec<String>,
    pub pdf: Option<String>,
    /// What went wrong after the vouchers existed (the log row, the PDF file): never a reason to
    /// hide the codes, which are shown only this once.
    pub warnings: Vec<String>,
}

/// `voucher list`: the issued vouchers (their hashes, never a code) and how many were redeemed.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ListDoc {
    pub vouchers: Vec<VoucherRow>,
    pub summary: Summary,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VoucherRow {
    pub code_hash: String,
    pub tier: Option<String>,
    pub months: Option<i64>,
    pub value_cents: Option<i64>,
    pub channel: String,
    pub redeemed: bool,
    pub voided: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Summary {
    pub issued: usize,
    pub redeemed: usize,
    pub voided: usize,
}

pub async fn list(ctl: &Ctl) -> anyhow::Result<ListDoc> {
    let rows = ctl
        .rows(
            "select code_hash, tier, months, value_cents, channel, redeemed, voided from vouchers order by channel, tier",
            vec![],
        )
        .await?;
    let flag = |r: &std::collections::BTreeMap<String, String>, c: &str| {
        r.get(c).map(|v| v == "1" || v == "true").unwrap_or(false)
    };
    let num = |r: &std::collections::BTreeMap<String, String>, c: &str| -> Option<i64> {
        r.get(c).and_then(|v| v.parse().ok())
    };
    let vouchers: Vec<VoucherRow> = rows
        .iter()
        .map(|r| VoucherRow {
            code_hash: r.get("code_hash").cloned().unwrap_or_default(),
            tier: r.get("tier").filter(|t| !t.is_empty()).cloned(),
            months: num(r, "months"),
            value_cents: num(r, "value_cents"),
            channel: r.get("channel").cloned().unwrap_or_default(),
            redeemed: flag(r, "redeemed"),
            voided: flag(r, "voided"),
        })
        .collect();
    Ok(ListDoc {
        summary: Summary {
            issued: vouchers.len(),
            redeemed: vouchers.iter().filter(|v| v.redeemed).count(),
            voided: vouchers.iter().filter(|v| v.voided).count(),
        },
        vouchers,
    })
}

pub fn list_text(d: &ListDoc) -> String {
    let mut out = format!(
        "{} voucher(s), {} redeemed, {} voided\n",
        d.summary.issued, d.summary.redeemed, d.summary.voided
    );
    for v in &d.vouchers {
        out.push_str(&format!(
            "  {}  {:<8} {:<10} {}{}\n",
            v.code_hash.get(..12).unwrap_or(&v.code_hash),
            v.tier.clone().unwrap_or_else(|| "any".into()),
            v.channel,
            if v.redeemed { "redeemed" } else { "open" },
            if v.voided { ", voided" } else { "" }
        ));
    }
    out
}

pub async fn issue(ctl: &Ctl, o: IssueOpts) -> anyhow::Result<Issued> {
    anyhow::ensure!(
        o.months > 0 || o.value_cents > 0,
        "a voucher is worth months or a value"
    );
    let master = ctl.token_master()?;
    let mut codes = Vec::new();
    let mut stmts = Vec::new();
    for _ in 0..o.count.max(1) {
        let code = voucher::generate();
        let normalized = voucher::normalize(&code)
            .ok_or_else(|| anyhow::anyhow!("generated code failed its own checksum"))?;
        let hash = voucher::hash(&normalized);
        // the token server gives nothing for a voucher without the seal of a token master
        let msg = azlin_token::money_seal::voucher_msg(
            &hash,
            o.tier.as_deref(),
            Some(o.months),
            Some(o.value_cents),
        );
        stmts.push(azlin_proto::hrana::Stmt::new(
            "insert into vouchers(code_hash, tier, months, value_cents, channel, mac) values(?,?,?,?,?,?)",
            args![
                hash,
                o.tier.clone(),
                o.months,
                o.value_cents,
                o.channel.clone(),
                azlin_token::money_seal::seal(&master, &msg)
            ],
        ));
        codes.push(code);
    }
    // the PDF first: one that cannot be made stops before any voucher exists
    let rendered = match &o.pdf {
        Some(_) => Some(render_pdf(
            &codes,
            o.tier.as_deref(),
            o.months,
            o.value_cents,
        )?),
        None => None,
    };
    // all or none: a voucher in Turso whose code nobody saw is worth money to no one
    ctl.client.transaction(&stmts).await?;
    let mut warnings = Vec::new();
    let detail = format!(
        "{} x {} {} ({})",
        codes.len(),
        o.months,
        o.tier.as_deref().unwrap_or("any tier"),
        o.channel
    );
    if let Some(w) = ctl.log_done("ctl", "voucher-issue", Some(&detail)).await {
        warnings.push(w);
    }
    // the PDF holds live bearer codes: created 0600 and replaced whole, never default-mode and
    // truncated in place (REVIEW28 C6-18)
    let pdf = match (&o.pdf, rendered) {
        (Some(p), Some(bytes)) => {
            match super::config::write_private(std::path::Path::new(p), &bytes) {
                Ok(()) => Some(p.clone()),
                Err(e) => {
                    warnings.push(format!(
                    "the PDF {p} was not written ({e}): the codes shown here are their only copy"
                ));
                    None
                }
            }
        }
        _ => None,
    };
    Ok(Issued {
        codes,
        pdf,
        warnings,
    })
}

fn pdf_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

/// One A4 page per 6 vouchers: QR code, the code in text, what it is worth, how to redeem.
pub fn render_pdf(
    codes: &[String],
    tier: Option<&str>,
    months: i64,
    value_cents: i64,
) -> anyhow::Result<Vec<u8>> {
    let worth = if months > 0 {
        format!(
            "{months} month(s){}",
            tier.map(|t| format!(" of {t}")).unwrap_or_default()
        )
    } else {
        format!("EUR {}.{:02}", value_cents / 100, value_cents % 100)
    };
    let per_page = 6;
    let mut pages: Vec<String> = Vec::new();
    for chunk in codes.chunks(per_page) {
        let mut c = String::new();
        let _ = writeln!(
            c,
            "BT /F1 16 Tf 40 800 Td (Azlin Storage vouchers: {}) Tj ET",
            pdf_escape(&worth)
        );
        let _ = writeln!(c, "BT /F1 9 Tf 40 785 Td (Redeem in AzDrive or the installer: scan the QR code or type the code. Each code works once. No account, no email.) Tj ET");
        for (i, code) in chunk.iter().enumerate() {
            let col = (i % 2) as f64;
            let row = (i / 2) as f64;
            let x0 = 40.0 + col * 260.0;
            let y0 = 740.0 - row * 230.0;
            let qr = qrcode::QrCode::with_error_correction_level(
                format!("azlin://voucher/{code}"),
                qrcode::EcLevel::M,
            )?;
            let w = qr.width();
            let module = 150.0 / w as f64;
            let colors = qr.to_colors();
            let _ = writeln!(c, "0 g");
            for (idx, color) in colors.iter().enumerate() {
                if *color == qrcode::Color::Dark {
                    let (mx, my) = ((idx % w) as f64, (idx / w) as f64);
                    let _ = writeln!(
                        c,
                        "{:.2} {:.2} {:.2} {:.2} re f",
                        x0 + mx * module,
                        y0 - (my + 1.0) * module,
                        module + 0.05,
                        module + 0.05
                    );
                }
            }
            let _ = writeln!(
                c,
                "BT /F2 11 Tf {:.1} {:.1} Td ({}) Tj ET",
                x0,
                y0 - 150.0 - 16.0,
                pdf_escape(code)
            );
            let _ = writeln!(
                c,
                "BT /F1 9 Tf {:.1} {:.1} Td ({}) Tj ET",
                x0,
                y0 - 150.0 - 30.0,
                pdf_escape(&worth)
            );
        }
        pages.push(c);
    }
    // objects: 1 catalog, 2 pages, 3 font F1, 4 font F2, then per page: page object + content stream
    let mut objs: Vec<String> = Vec::new();
    objs.push("<< /Type /Catalog /Pages 2 0 R >>".into());
    let page_ids: Vec<usize> = (0..pages.len()).map(|i| 5 + i * 2).collect();
    objs.push(format!(
        "<< /Type /Pages /Kids [{}] /Count {} >>",
        page_ids
            .iter()
            .map(|i| format!("{i} 0 R"))
            .collect::<Vec<_>>()
            .join(" "),
        pages.len()
    ));
    objs.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    objs.push("<< /Type /Font /Subtype /Type1 /BaseFont /Courier-Bold >>".into());
    for (i, content) in pages.iter().enumerate() {
        let content_id = 6 + i * 2;
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {content_id} 0 R >>"));
        objs.push(format!(
            "<< /Length {} >>\nstream\n{}\nendstream",
            content.len(),
            content
        ));
    }
    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        let _ = write!(out, "{} 0 obj\n{}\nendobj\n", i + 1, o);
    }
    let xref = out.len();
    let _ = write!(out, "xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
    for off in offsets {
        let _ = writeln!(out, "{off:010} 00000 n ");
    }
    let _ = write!(
        out,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
        objs.len() + 1
    );
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_has_pages_and_codes() {
        let codes: Vec<String> = (0..7).map(|_| voucher::generate()).collect();
        let pdf = render_pdf(&codes, Some("1TB"), 12, 0).unwrap();
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.4"));
        assert_eq!(text.matches("/Type /Page ").count(), 2);
        for c in &codes {
            assert!(text.contains(c.as_str()));
        }
        assert!(text.trim_end().ends_with("%%EOF"));
    }

    /// The token master that seals a voucher's row.
    fn sealing() -> [(&'static str, String); 1] {
        let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
        [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())]
    }

    /// `voucher issue` stores the hashes of the codes and never a code, all of them or none (a
    /// voucher in Turso whose code nobody saw is worth money to no one), and refuses a voucher
    /// worth nothing (REVIEW28 C6-TS4).
    #[test]
    fn c6_ts4_issue_stores_hashes_only_and_all_or_none() {
        let dir = tempfile::tempdir().unwrap();
        super::super::schema::tests::with_db_vars(
            dir.path(),
            "trial",
            &sealing(),
            |ctl| async move {
                ctl.apply_schema().await.unwrap();
                let opts = |count: u32| IssueOpts {
                    tier: Some("1TB".into()),
                    months: 12,
                    value_cents: 0,
                    count,
                    channel: "cash".into(),
                    pdf: None,
                };
                let issued = issue(&ctl, opts(3)).await.unwrap();
                assert_eq!(issued.codes.len(), 3);
                let listed = list(&ctl).await.unwrap();
                assert_eq!(listed.summary.issued, 3);
                for c in &issued.codes {
                    let normalized = voucher::normalize(c).expect("a code that checks");
                    let hash = voucher::hash(&normalized);
                    assert!(
                        listed.vouchers.iter().any(|v| v.code_hash == hash),
                        "the hash of {c} is stored"
                    );
                    assert!(
                        listed.vouchers.iter().all(|v| v.code_hash != *c),
                        "never the code"
                    );
                }
                // a voucher worth nothing is refused before anything is written
                let nothing = IssueOpts {
                    months: 0,
                    value_cents: 0,
                    ..opts(1)
                };
                assert!(issue(&ctl, nothing).await.is_err());
                // a later insert of the batch fails: none of the batch is stored
                let refuse = "create trigger refuse_third before insert on vouchers \
                          when (select count(*) from vouchers) >= 4 \
                          begin select raise(abort, 'the third is refused'); end";
                ctl.client.execute(refuse, vec![]).await.unwrap();
                let failed = issue(&ctl, opts(3)).await.err().expect("a failed batch");
                assert!(format!("{failed:#}").contains("refused"), "{failed:#}");
                assert_eq!(list(&ctl).await.unwrap().summary.issued, 3, "all or none");
            },
        );
    }

    /// REVIEW28 C6-18: the PDF holds the live bearer codes (shown only once) and was written with
    /// the umask's mode, truncated in place. It is private from its first byte now.
    #[cfg(unix)]
    #[test]
    fn c6_18_the_voucher_pdf_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("vouchers.pdf");
        let given = pdf.display().to_string();
        std::fs::write(&pdf, b"an older file with the default mode").unwrap();
        std::fs::set_permissions(&pdf, std::fs::Permissions::from_mode(0o644)).unwrap();
        super::super::schema::tests::with_db_vars(
            dir.path(),
            "trial",
            &sealing(),
            |ctl| async move {
                ctl.apply_schema().await.unwrap();
                let opts = IssueOpts {
                    tier: Some("1TB".into()),
                    months: 12,
                    value_cents: 0,
                    count: 2,
                    channel: "test".into(),
                    pdf: Some(given.clone()),
                };
                let issued = issue(&ctl, opts).await.unwrap();
                assert_eq!(issued.pdf, Some(given), "{:?}", issued.warnings);
                assert_eq!(issued.codes.len(), 2);
            },
        );
        let mode = std::fs::metadata(&pdf).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the codes' file is the owner's alone");
        let text = std::fs::read(&pdf).unwrap();
        assert!(text.starts_with(b"%PDF-1.4"), "replaced whole");
    }
}
