//! The disk engine speaks Portuguese; this is the same text in English. `{}` stands for a value.
const TEXTS: &[(&str, &str)] = &[
    ("LBA 0 sem assinatura 0x55AA (MBR apagado ou corrompido)", "LBA 0 has no 0x55AA signature (MBR erased or corrupted)"),
    ("GPT secundário ausente ou corrompido", "Secondary GPT missing or corrupted"),
    ("GPT primário ausente ou corrompido (dá para restaurar do secundário)", "Primary GPT missing or corrupted (it can be restored from the secondary)"),
    ("MBR protetivo presente mas nenhum GPT válido", "Protective MBR present but no valid GPT"),
    ("GPT encontrado mas os CRCs não conferem nas duas cópias", "GPT found but the CRCs do not match in either copy"),
    ("Nenhuma tabela de partições válida: use a varredura de VBR para reconstruir", "No valid partition table: search for lost volumes to rebuild it"),
    ("Há setores ilegíveis onde ficam a tabela ou o começo das partições", "There are unreadable sectors where the table or the start of the partitions is"),
    ("As duas cópias do GPT estão íntegras: nada a fazer.", "Both copies of the GPT are intact: nothing to do."),
    ("Nenhuma cópia íntegra do GPT. Use a varredura de VBR para reconstruir a tabela.", "No intact copy of the GPT. Search for lost volumes to rebuild the table."),
    ("GPT secundário não encontrado", "Secondary GPT not found"),
    ("GPT secundário está corrompido", "The secondary GPT is corrupted"),
    ("GPT primário não encontrado", "Primary GPT not found"),
    ("GPT primário está corrompido", "The primary GPT is corrupted"),
    ("GPT primário reconstruído a partir do secundário (LBA {}).", "Primary GPT rebuilt from the secondary (LBA {})."),
    ("GPT secundário reconstruído no fim do disco (LBA {}).", "Secondary GPT rebuilt at the end of the disk (LBA {})."),
    ("LBA 0 estava sem assinatura: um MBR protetivo também será gravado.", "LBA 0 had no signature: a protective MBR will be written too."),
    ("GPT ajustado ao novo tamanho: espaço livre no fim agora vai até o LBA {}.", "GPT adjusted to the new size: the free space at the end now goes up to LBA {}."),
    ("O resto do GPT antigo no fim do destino foi apagado.", "What was left of the old GPT at the end of the target was erased."),
    ("{} em LBA {} ignorado (tipo não suportado no MBR).", "{} at LBA {} skipped (type not supported by MBR)."),
    ("{} em LBA {} ignorado (sobrepõe outro volume ou passa do fim do disco).", "{} at LBA {} skipped (overlaps another volume or goes past the end of the disk)."),
    ("{} em LBA {} passa de 2 TiB: MBR não consegue endereçar, use GPT.", "{} at LBA {} is beyond 2 TiB: MBR cannot address it, use GPT."),
    ("Mais de 4 volumes: só os 4 primeiros cabem no MBR.", "More than 4 volumes: only the first 4 fit in the MBR."),
    ("Nenhum volume reconhecido para montar o MBR.", "No volume recognized to build the MBR."),
    ("Sem código de boot no LBA 0: o disco volta a ser lido como dados; para dar boot, rode bootsect /nt60 depois.", "No boot code in LBA 0: the disk can be read as data again; to boot from it, run bootsect /nt60 afterwards."),
    ("restauração do backup", "restore from backup"),
    ("edição manual", "manual edit"),
    ("entradas do GPT primário", "primary GPT entries"),
    ("cabeçalho do GPT primário", "primary GPT header"),
    ("entradas do GPT secundário", "secondary GPT entries"),
    ("cabeçalho do GPT secundário", "secondary GPT header"),
    ("GPT antigo do destino", "old GPT of the target"),
    ("cabeçalho primário apontando para o novo secundário", "primary header pointing to the new secondary"),
    ("cabeçalho primário (disco maior)", "primary header (larger disk)"),
    ("MBR protetivo com o novo tamanho", "protective MBR with the new size"),
    ("MBR protetivo", "protective MBR"),
    ("GPT protetivo", "protective GPT"),
    ("Estendida", "Extended"),
    ("Recuperação (Windows RE)", "Recovery (Windows RE)"),
    ("Desconhecido", "Unknown"),
    ("MBR reconstruído com {} partição(ões)", "MBR rebuilt with {} partition(s)"),
    ("partição {} marcada como ativa", "partition {} set as active"),
    ("O disco {} contém o Windows em uso. Gravação recusada.", "Disk {} holds the Windows in use. Write refused."),
    ("partição {} não existe no MBR", "partition {} does not exist in the MBR"),
    ("partição {} não existe", "partition {} does not exist"),
    ("partição {} passa do fim do disco", "partition {} goes past the end of the disk"),
    ("LBA {} fora do disco ({})", "LBA {} is outside the disk ({})"),
    ("LBA fora do disco", "LBA is outside the disk"),
    ("setores diferentes ({} x {}): clone de disco inteiro quebraria a tabela; clone partição por partição", "different sector sizes ({} x {}): copying the whole disk would break the table; copy partition by partition"),
    ("destino ({} bytes) menor que a origem ({} bytes)", "the target ({} bytes) is smaller than the source ({} bytes)"),
    ("destino não alinhado ao setor da origem", "the target is not aligned to the sectors of the source"),
    ("o backup foi feito com outro tamanho de setor", "the backup was made with another sector size"),
    ("o backup grava no LBA {}, fora deste disco", "the backup writes to LBA {}, outside this disk"),
    ("arquivo não é um backup de setores do DarkHub", "this file is not a DarkHub sector backup"),
    ("backup truncado", "the backup is cut short"),
    ("a tabela de entradas não cabe antes do primeiro setor utilizável", "the entry table does not fit before the first usable sector"),
    ("não há espaço no fim do disco para o GPT secundário", "there is no room at the end of the disk for the secondary GPT"),
    ("o setor {} não ficou como esperado depois da gravação", "sector {} is not as expected after writing"),
    ("volume(s) em uso no disco {}. Feche os programas que usam essas unidades (ou use --force-dismount).{}", "volumes in use on disk {}. Close the programs that use them.{}"),
];

/// Text of the engine in the language of the app. Unknown text (Windows' own errors) stays as it came.
pub fn engine_text(t: &dh_core::i18n::I18n, s: &str) -> String {
    let mut s = s.to_string();
    // what Rust adds to an error of Windows says nothing to a person
    while let Some((at, end)) = s.find(" (os error ").and_then(|a| Some((a, a + s[a..].find(')')? + 1))) {
        let dot = s[..at].ends_with('.') && s[end..].starts_with('.');
        s.replace_range(at..end + usize::from(dot), "");
    }
    if t.lang == dh_core::i18n::Lang::Pt {
        return s.replace(" (ou use --force-dismount)", "");
    }
    TEXTS.iter().find_map(|(pt, en)| fill(pt, en, &s)).unwrap_or(s)
}

fn fill(pt: &str, en: &str, s: &str) -> Option<String> {
    let mut parts = pt.split("{}");
    let mut rest = s.strip_prefix(parts.next()?)?;
    let mut out = en.to_string();
    for p in parts {
        let at = if p.is_empty() { rest.len() } else { rest.find(p)? };
        out = out.replacen("{}", &rest[..at], 1);
        rest = &rest[at + p.len()..];
    }
    rest.is_empty().then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::{I18n, Lang};
    #[test]
    fn english_keeps_the_values() {
        let t = I18n::new(Lang::En);
        assert_eq!(engine_text(&t, "NTFS em LBA 2048 ignorado (tipo não suportado no MBR)."), "NTFS at LBA 2048 skipped (type not supported by MBR).");
        assert_eq!(engine_text(&t, "partição 3 não existe no MBR"), "partition 3 does not exist in the MBR");
        assert_eq!(engine_text(&t, "MBR protetivo"), "protective MBR");
        assert_eq!(engine_text(&t, "algo novo"), "algo novo");
        for (from, to) in [("O dispositivo não está pronto. (os error 21).", "O dispositivo não está pronto."), ("E:: não abriu (Acesso negado. (os error 5))", "E:: não abriu (Acesso negado.)"), ("(os error", "(os error")] {
            assert_eq!([engine_text(&t, from), engine_text(&I18n::new(Lang::Pt), from)], [to, to]);
        }
        assert!(engine_text(&t, "volume(s) em uso no disco 2: X [\"E:\\\\\"]. Feche os programas que usam essas unidades (ou use --force-dismount).. ").starts_with("volumes in use on disk 2: X"));
        for (pt, en) in TEXTS {
            assert_eq!(pt.matches("{}").count(), en.matches("{}").count(), "{pt}");
        }
    }
}
