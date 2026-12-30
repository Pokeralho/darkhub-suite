//! DarkHub Disk Rescue: low-level disk engine used by the "Disk Studio & Rescue" page.
//!
//! Short commands print one JSON object (`{"ok":true,...}` / `{"ok":false,"code":..,"error":..}`).
//! Long ones print NDJSON events (`progress`, `found`...) and finish with `{"event":"done","ok":..}`.
//! `request_cancel` stops a long command, leaving the destination consistent (the program calls it when a line
//! `cancel` arrives on stdin). The native app links this library; the program is a thin shell around `execute`.
mod carve;
mod copy;
mod device;
mod parts;
mod repair;
mod util;
#[cfg(windows)]
mod win;
#[cfg(test)]
mod tests;

use copy::Region;
use device::{open_target, read_sectors, BlockDevice, FileDevice, Target};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use util::{Fail, Progress, R, Sink};

pub use device::Target as DiskTarget;
pub use util::{emit, request_cancel};

struct Args {
    cmd: String,
    pos: Vec<String>,
    opts: HashMap<String, String>,
}

impl Args {
    fn parse(argv: &[String]) -> Args {
        let mut pos = Vec::new();
        let mut opts = HashMap::new();
        let mut i = 0;
        while i < argv.len() {
            let a = &argv[i];
            if let Some(k) = a.strip_prefix("--") {
                if let Some((k, v)) = k.split_once('=') {
                    opts.insert(k.to_string(), v.to_string());
                } else if i + 1 < argv.len() && !argv[i + 1].starts_with("--") {
                    opts.insert(k.to_string(), argv[i + 1].clone());
                    i += 1;
                } else {
                    opts.insert(k.to_string(), "true".into());
                }
            } else {
                pos.push(a.clone());
            }
            i += 1;
        }
        let cmd = if pos.is_empty() { String::new() } else { pos.remove(0) };
        Args { cmd, pos, opts }
    }
    fn get(&self, k: &str) -> Option<&str> {
        self.opts.get(k).map(|s| s.as_str())
    }
    fn flag(&self, k: &str) -> bool {
        self.get(k).is_some_and(|v| v != "false")
    }
    fn need(&self, k: &str) -> R<&str> {
        self.get(k).ok_or_else(|| Fail::new("bad_args", format!("falta --{k}")))
    }
    fn num(&self, k: &str) -> R<Option<i64>> {
        self.get(k).map(|v| v.parse::<i64>().map_err(|_| Fail::new("bad_args", format!("--{k} precisa ser um número")))).transpose()
    }
    fn target(&self, key: &str) -> R<Target> {
        let s = if key == "target" { self.pos.first().map(|s| s.as_str()).or(self.get("target")) } else { self.get(key) };
        s.map(Target::parse).ok_or_else(|| Fail::new("bad_args", format!("falta o alvo ({key})")))
    }
    fn sector(&self) -> R<Option<u32>> {
        Ok(self.num("sector-size")?.map(|v| v as u32).filter(|v| *v == 512 || *v == 4096))
    }
}

fn system_disks() -> Vec<u32> {
    #[cfg(windows)]
    return win::system_disks();
    #[cfg(not(windows))]
    Vec::new()
}

/// Rules for any command that writes to `t`: never the Windows disk, and a physical disk only with
/// `--confirm-disk N` naming the same disk.
pub fn guard_write(t: &Target, confirm: Option<i64>, sys: &[u32]) -> R<()> {
    if let Target::Image(p) = t {
        if device::is_raw_device_path(p) {
            return Err(Fail::new("bad_target", format!("{p} é um dispositivo/volume, não um arquivo de imagem. Use disk:N para discos físicos.")));
        }
    }
    if let Target::Disk(n) = t {
        if sys.is_empty() {
            return Err(Fail::new("system_unknown", "Não foi possível saber qual é o disco do Windows. Gravação recusada."));
        }
        if sys.contains(n) {
            return Err(Fail::new("system_disk", format!("O disco {n} contém o Windows em uso. Gravação recusada.")));
        }
        if confirm != Some(*n as i64) {
            return Err(Fail::new("confirm_required", format!("Confirme o disco de destino com --confirm-disk {n}.")));
        }
    }
    Ok(())
}

/// Copies never land on a disk that may start a system, not even on one of its partitions. Repairs still may.
pub(crate) fn refuse_efi(dev: &mut dyn BlockDevice, n: u32) -> R<()> {
    match parts::efi_block(dev)? {
        Some("efi_disk") => Err(Fail::new("efi_disk", format!("O disco {n} tem uma partição EFI (de inicialização). Cópia recusada; nada foi gravado."))),
        Some(code) => Err(Fail::new(code, format!("Não foi possível ler a tabela do disco {n} para saber se ele tem uma partição EFI. Cópia recusada; nada foi gravado."))),
        None => Ok(()),
    }
}

/// Opens a target and makes sure it is still the disk that was chosen (`--<key> <identity of list-drives>`).
fn open(a: &Args, key: &str, t: &Target, write: bool) -> R<Box<dyn BlockDevice>> {
    let dev = open_target(t, write, a.sector()?)?;
    check_id(a.get(key), dev.as_ref())?;
    Ok(dev)
}
pub(crate) fn check_id(want: Option<&str>, dev: &dyn BlockDevice) -> R<()> {
    match (want.filter(|w| !w.is_empty()), dev.identity()) {
        (Some(w), Some(now)) if w != now => Err(Fail::new("disk_changed", "Este número de disco agora é de outro disco. Nada foi gravado.")),
        _ => Ok(()),
    }
}

fn region_of(dev: &mut dyn BlockDevice, part: Option<i64>) -> R<(Region, Value)> {
    let ss = dev.sector_size() as u64;
    match part {
        None => Ok((Region { offset: 0, len: dev.size() }, json!({ "kind": "disk" }))),
        Some(idx) => {
            let (_, parts) = parts::partitions(dev)?;
            let p = parts.into_iter().find(|p| p.index as i64 == idx).ok_or_else(|| Fail::new("bad_args", format!("partição {idx} não existe")))?;
            if (p.start_lba + p.sectors) * ss > dev.size() {
                return Err(Fail::new("layout", format!("partição {idx} passa do fim do disco")));
            }
            Ok((Region { offset: p.start_lba * ss, len: p.sectors * ss }, json!({ "kind": "partition", "index": idx, "start_lba": p.start_lba, "sectors": p.sectors })))
        }
    }
}

fn plan_result(dev: &mut dyn BlockDevice, plan: &repair::Plan, a: &Args, t: &Target) -> R<Value> {
    let diff = plan.describe(dev)?;
    if a.flag("dry-run") || plan.writes.is_empty() {
        return Ok(json!({ "dry_run": true, "plan": diff }));
    }
    guard_write(t, a.num("confirm-disk")?, &system_disks())?;
    let backup = a.need("backup")?.to_string();
    // Reopen for writing (on a physical disk this locks and dismounts its volumes).
    let mut w = open(a, "target-id", t, true)?;
    // what was reviewed, over what was there: neither may have changed
    if plan.describe(w.as_mut())?["digest"].as_str() != a.get("plan-digest").or(diff["digest"].as_str()) {
        return Err(Fail::new("plan_changed", "O disco mudou depois da revisão. Nada foi gravado."));
    }
    let applied = repair::apply(w.as_mut(), plan, &backup)?;
    Ok(json!({ "dry_run": false, "plan": diff, "result": applied }))
}

fn hex_rows(data: &[u8], base: u64) -> Vec<Value> {
    data.chunks(16)
        .enumerate()
        .map(|(i, c)| {
            json!({
                "offset": base + (i * 16) as u64,
                "hex": c.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "),
                "ascii": c.iter().map(|&b| if (32..127).contains(&b) { b as char } else { '.' }).collect::<String>(),
            })
        })
        .collect()
}

fn read_sector_cmd(a: &Args) -> R<Value> {
    let t = a.target("target")?;
    let mut dev = open(a, "target-id", &t, false)?;
    let total = dev.total_sectors();
    let req = a.num("lba")?.unwrap_or(0);
    let lba = if req < 0 { total as i64 + req } else { req };
    if lba < 0 || lba as u64 >= total {
        return Err(Fail::new("bad_args", format!("LBA {req} fora do disco (0..{})", total.saturating_sub(1))));
    }
    let count = a.num("count")?.unwrap_or(1).clamp(1, 64) as u64;
    let count = count.min(total - lba as u64);
    let data = read_sectors(dev.as_mut(), lba as u64, count)?;
    let ss = dev.sector_size() as u64;
    let s = &data[..data.len().min(ss as usize)];
    let mbr = parts::parse_mbr(s);
    let vbr = parts::detect_vbr(s, lba as u64, ss as u32);
    let gpt = if s.len() >= 92 && &s[..8] == b"EFI PART" {
        let hs = (parts::u32le(s, 12) as usize).clamp(92, s.len());
        json!({ "my_lba": parts::u64le(s, 24), "alternate_lba": parts::u64le(s, 32), "entries_lba": parts::u64le(s, 72), "num_entries": parts::u32le(s, 80), "crc_ok": parts::header_crc(s, hs) == parts::u32le(s, 16), "disk_guid": parts::guid_str(&s[56..72]) })
    } else {
        Value::Null
    };
    Ok(json!({
        "target": t.display(), "lba": lba, "requested_lba": req, "count": count, "total_sectors": total, "sector_size": ss,
        "raw_hex": util::hex(&data), "rows": hex_rows(&data, lba as u64 * ss),
        "decoded": {
            "signature_55aa": mbr.signature_ok,
            "mbr_entries": if vbr.is_none() { mbr.entries.iter().map(|e| json!({ "slot": e.slot, "boot_flag": e.boot, "type": format!("0x{:02X}", e.ptype), "type_name": parts::mbr_type_name(e.ptype), "lba_start": e.lba_start, "sectors": e.sectors })).collect::<Vec<_>>() } else { vec![] },
            "vbr": vbr.map(|v| json!({ "fs": v.fs, "sectors": v.sectors, "label": v.label })),
            "gpt_header": gpt,
            "oem_id": String::from_utf8_lossy(&s[3..11.min(s.len())]).trim().to_string(),
        }
    }))
}

fn write_sector_cmd(a: &Args) -> R<Value> {
    let t = a.target("target")?;
    let mut dev = open(a, "target-id", &t, false)?;
    let ss = dev.sector_size() as usize;
    let lba = a.num("lba")?.ok_or_else(|| Fail::new("bad_args", "falta --lba"))?;
    if lba < 0 || lba as u64 >= dev.total_sectors() {
        return Err(Fail::new("bad_args", "LBA fora do disco"));
    }
    let data = util::unhex(a.need("hex")?)?;
    if data.is_empty() || data.len() % ss != 0 {
        return Err(Fail::new("bad_args", format!("os dados precisam ter múltiplos de {ss} bytes")));
    }
    let mut plan = repair::Plan::default();
    plan.writes.push(repair::SectorWrite { lba: lba as u64, data, what: "edição manual".into() });
    plan_result(dev.as_mut(), &plan, a, &t)
}

/// Restoring an image onto the disk that holds its file would erase it halfway.
fn image_inside(st: &Target, dt: &Target) -> R<()> {
    #[cfg(windows)]
    if let (Target::Image(p), Target::Disk(n)) = (st, dt) {
        if win::disks_of_path(p).is_some_and(|d| d.contains(n)) {
            return Err(Fail::new("image_inside", "a imagem está guardada no próprio disco de destino"));
        }
    }
    let _ = (st, dt);
    Ok(())
}

/// An image that stopped halfway keeps the table of the whole disk: restored, it would look good and have files cut in half.
/// One of its partitions may still be restored alone, if it is there to its end.
fn image_cut(src: &mut dyn BlockDevice) -> R<()> {
    let ss = src.sector_size() as u64;
    // one partition, or a stick without a table: the file system says how long it is, and its boot code is not a table
    let ends: Vec<u64> = match parts::detect_vbr(&read_sectors(src, 0, 1)?, 0, ss as u32) {
        Some(v) => vec![v.sectors],
        None => parts::partitions(src)?.1.iter().map(|p| p.start_lba.saturating_add(p.sectors)).collect(),
    };
    if ends.iter().any(|e| e.checked_mul(ss).is_none_or(|e| e > src.size())) {
        return Err(Fail::new("image_cut", "o arquivo de imagem termina antes do fim das partições dele"));
    }
    Ok(())
}

/// clone / image-create / image-restore share this: copy a disk or partition onto another disk, partition or file.
fn clone_cmd(a: &Args, prog: &mut Progress) -> R<Value> {
    let st = a.target("source")?;
    let dt = a.target("target")?;
    if st == dt {
        return Err(Fail::new("bad_args", "origem e destino são o mesmo"));
    }
    let mut src = open(a, "source-id", &st, false)?;
    let (sr, sinfo) = region_of(src.as_mut(), a.num("source-part")?)?;
    let create = a.flag("create");
    #[cfg(windows)]
    if let (Target::Disk(n), Target::Image(p)) = (&st, &dt) {
        match win::disks_of_path(p) {
            Some(d) if d.contains(n) => return Err(Fail::new("same_disk", "a imagem não pode ser salva no mesmo disco que está sendo copiado")),
            Some(_) => {}
            None => return Err(Fail::new("same_disk_unknown", "não foi possível confirmar em qual disco a imagem seria salva; escolha uma pasta numa unidade local")),
        }
    }
    if create {
        let Target::Image(p) = &dt else { return Err(Fail::new("bad_args", "--create só vale para arquivo de imagem")) };
        if std::path::Path::new(p).exists() && !a.flag("overwrite") {
            return Err(Fail::new("exists", "o arquivo de imagem já existe (use --overwrite)"));
        }
        if a.flag("dry-run") {
            return Ok(json!({ "dry_run": true, "source": sinfo, "bytes": sr.len }));
        }
        let new = !std::path::Path::new(p).exists();
        // refused before the first byte: an older image with this name is still good
        let mut dst = FileDevice::create(p, sr.len, src.sector_size()).map_err(|e| match Fail::from(e) {
            f if f.code == "disk_full" => Fail { code: "no_room", ..f },
            f => f,
        })?;
        let r = finish_copy(a, src.as_mut(), sr, &mut dst, Region { offset: 0, len: sr.len }, sinfo, json!({ "kind": "image", "path": p }), prog, false);
        if r.as_ref().map_or(true, |v| v["cancelled"] == true && v["bytes"].as_u64() < Some(sr.len)) {
            // of a disk that is failing, what was read is worth keeping; the rest of the file is only room taken
            let empty = dst.keep_written() == 0;
            drop(dst);
            if new && empty {
                let _ = std::fs::remove_file(p);
            }
        }
        return r;
    }
    image_inside(&st, &dt)?;
    if matches!(st, Target::Image(_)) && a.get("source-part").is_none() {
        image_cut(src.as_mut())?;
    }
    let mut probe = open(a, "target-id", &dt, false)?;
    if let Target::Disk(n) = &dt {
        refuse_efi(probe.as_mut(), *n)?;
    }
    if probe.sector_size() != src.sector_size() && a.get("source-part").is_none() {
        return Err(Fail::new("sector_mismatch", format!("setores diferentes ({} x {}): clone de disco inteiro quebraria a tabela; clone partição por partição", src.sector_size(), probe.sector_size())));
    }
    let (dr, dinfo) = region_of(probe.as_mut(), a.num("target-part")?)?;
    if dr.len < sr.len {
        return Err(Fail::new("target_too_small", format!("destino ({} bytes) menor que a origem ({} bytes)", dr.len, sr.len)));
    }
    if dr.offset % src.sector_size() as u64 != 0 {
        return Err(Fail::new("layout", "destino não alinhado ao setor da origem"));
    }
    // the places the user agreed to, and the table they come from
    let first = 34.min(probe.total_sectors());
    let mut digest = Sha256::new();
    digest.update(format!("{sr:?} {dr:?}"));
    digest.update(read_sectors(probe.as_mut(), 0, first)?);
    let digest = util::hex(&digest.finalize());
    drop(probe);
    if a.flag("dry-run") {
        return Ok(json!({ "dry_run": true, "source": sinfo, "target": dinfo, "bytes": sr.len, "target_bytes": dr.len, "digest": digest }));
    }
    if a.get("plan-digest").is_some_and(|d| d != digest) {
        return Err(Fail::new("plan_changed", "O disco mudou depois da revisão. Nada foi gravado."));
    }
    guard_write(&dt, a.num("confirm-disk")?, &system_disks())?;
    let mut dst = open(a, "target-id", &dt, true)?;
    let whole_disk = a.get("source-part").is_none() && a.get("target-part").is_none();
    finish_copy(a, src.as_mut(), sr, dst.as_mut(), dr, sinfo, dinfo, prog, whole_disk)
}

#[allow(clippy::too_many_arguments)]
fn finish_copy(a: &Args, src: &mut dyn BlockDevice, sr: Region, dst: &mut dyn BlockDevice, dr: Region, sinfo: Value, dinfo: Value, prog: &mut Progress, whole_disk: bool) -> R<Value> {
    let chunk = (a.num("chunk-mb")?.unwrap_or(8).clamp(1, 64) as usize) << 20;
    let res = copy::copy_region(src, sr, dst, dr.offset, chunk, prog)?;
    let mut out = json!({
        "source": sinfo, "target": dinfo, "bytes": res.bytes, "total": sr.len, "cancelled": res.cancelled,
        "source_sha256": res.source_sha256, "bad_sectors": res.stats.bad_count, "bad_sector_list": res.stats.bad_sectors,
        "seconds": res.seconds,
    });
    if res.cancelled {
        return Ok(out);
    }
    // Verify the raw copy before the GPT is moved (that changes header sectors on purpose).
    if a.flag("verify") {
        let (h, unread, c) = copy::hash_region(dst, Region { offset: dr.offset, len: sr.len }, chunk, "verify", prog)?;
        if c {
            out["cancelled"] = json!(true);
            return Ok(out);
        }
        out["verified"] = json!(h == res.source_sha256 && unread.bad_count == 0);
        out["target_sha256"] = json!(h);
    }
    if whole_disk && dst.size() > sr.len {
        let plan = repair::plan_fix_gpt_after_grow(dst)?;
        if !plan.writes.is_empty() {
            for w in &plan.writes {
                dst.write_at(w.lba * dst.sector_size() as u64, &w.data)?;
            }
            dst.flush()?;
            out["gpt_resized"] = json!(plan.notes);
        }
    }
    Ok(out)
}

fn run(a: &Args, prog: &mut Progress) -> R<Value> {
    match a.cmd.as_str() {
        "list-drives" => {
            #[cfg(windows)]
            return Ok(win::list_drives());
            #[cfg(not(windows))]
            Ok(json!({ "drives": [] }))
        }
        "inspect" => {
            let t = a.target("target")?;
            let mut dev = open(a, "target-id", &t, false)?;
            let mut v = parts::inspect(dev.as_mut())?;
            v["target"] = json!(t.display());
            Ok(v)
        }
        "probe-lock" => {
            #[cfg(windows)]
            if let Target::Disk(n) = a.target("target")? {
                return Ok(win::probe_locks(n));
            }
            Err(Fail::new("bad_args", "probe-lock precisa de um disco físico"))
        }
        "read-sector" => read_sector_cmd(a),
        "write-sector" => write_sector_cmd(a),
        "restore-gpt" => {
            let t = a.target("target")?;
            let mut dev = open(a, "target-id", &t, false)?;
            let plan = repair::plan_restore_gpt(dev.as_mut(), a.get("mode").unwrap_or("auto"))?;
            plan_result(dev.as_mut(), &plan, a, &t)
        }
        "scan-vbr" | "rebuild-mbr" => {
            let t = a.target("target")?;
            let mut dev = open(a, "target-id", &t, false)?;
            let max = a.num("max-lba")?.map(|v| v as u64);
            let found: Vec<Value> = match a.get("volumes").filter(|_| a.cmd == "rebuild-mbr") {
                // the answer of a finished `scan-vbr`: a scan takes hours on a large disk
                Some(v) => serde_json::from_str(v).map_err(|e| Fail::new("bad_args", e.to_string()))?,
                None => repair::scan_vbrs(dev.as_mut(), max, prog)?,
            };
            if a.cmd == "scan-vbr" {
                return Ok(json!({ "volumes": found, "cancelled": util::cancelled() }));
            }
            if util::cancelled() {
                return Err(Fail::new("cancelled", "A busca foi cancelada: sem ela inteira não há plano."));
            }
            let plan = repair::plan_rebuild_mbr(dev.as_mut(), &found, a.flag("active"))?;
            let mut r = plan_result(dev.as_mut(), &plan, a, &t)?;
            r["volumes"] = json!(found);
            Ok(r)
        }
        "set-active" => {
            let t = a.target("target")?;
            let mut dev = open(a, "target-id", &t, false)?;
            let slot = a.num("slot")?.ok_or_else(|| Fail::new("bad_args", "falta --slot"))? as u8;
            let plan = repair::plan_set_active(dev.as_mut(), slot)?;
            plan_result(dev.as_mut(), &plan, a, &t)
        }
        "backup-table" => {
            let t = a.target("target")?;
            let mut dev = open(a, "target-id", &t, false)?;
            let total = dev.total_sectors();
            let n = 34.min(total);
            let mut ranges = vec![(0, n)];
            if total > 2 * n {
                ranges.push((total - 33, 33));
            }
            let out = a.need("out")?;
            let bytes = repair::save_backup(dev.as_mut(), &ranges, out)?;
            Ok(json!({ "out": out, "bytes": bytes, "ranges": ranges }))
        }
        "restore-backup" => {
            let t = a.target("target")?;
            let mut dev = open(a, "target-id", &t, false)?;
            let bk = repair::load_backup(a.need("from")?)?;
            let ss = bk.sector_size;
            if ss != dev.sector_size() {
                return Err(Fail::new("sector_mismatch", "o backup foi feito com outro tamanho de setor"));
            }
            bk.check_target(dev.as_mut())?;
            let writes = bk.writes;
            if let Some(w) = writes.iter().find(|w| w.lba.checked_mul(ss as u64).and_then(|a| a.checked_add(w.data.len() as u64)).is_none_or(|end| end > dev.size())) {
                return Err(Fail::new("layout", format!("o backup grava no LBA {}, fora deste disco", w.lba)));
            }
            let plan = repair::Plan { writes, notes: vec![] };
            plan_result(dev.as_mut(), &plan, a, &t)
        }
        "clone" => clone_cmd(a, prog),
        "verify" => {
            let mut s = open_target(&a.target("source")?, false, a.sector()?)?;
            let mut d = open_target(&a.target("target")?, false, a.sector()?)?;
            let (sr, _) = region_of(s.as_mut(), a.num("source-part")?)?;
            let (mut dr, _) = region_of(d.as_mut(), a.num("target-part")?)?;
            dr.len = sr.len.min(dr.len);
            let chunk = 8 << 20;
            let (h1, b1, c1) = copy::hash_region(s.as_mut(), sr, chunk, "hash-source", prog)?;
            if c1 {
                return Ok(json!({ "cancelled": true }));
            }
            let (h2, b2, c2) = copy::hash_region(d.as_mut(), dr, chunk, "hash-target", prog)?;
            Ok(json!({ "cancelled": c2, "source_sha256": h1, "target_sha256": h2, "match": !c2 && h1 == h2 && sr.len == dr.len, "bytes": sr.len, "bad_sectors": b1.bad_count + b2.bad_count }))
        }
        "hash" => {
            let mut s = open_target(&a.target("target")?, false, a.sector()?)?;
            let (r, info) = region_of(s.as_mut(), a.num("part")?)?;
            let (h, b, c) = copy::hash_region(s.as_mut(), r, 8 << 20, "hash", prog)?;
            Ok(json!({ "sha256": h, "bytes": r.len, "region": info, "cancelled": c, "bad_sectors": b.bad_count }))
        }
        "surface-test" => {
            let mut s = open(a, "target-id", &a.target("target")?, false)?;
            let (r, _) = region_of(s.as_mut(), a.num("part")?)?;
            let block = (a.num("block-kb")?.unwrap_or(1024).clamp(4, 16384) as usize) << 10;
            copy::surface_test(s.as_mut(), r, block, 600, prog)
        }
        "carve" => {
            let t = a.target("target")?;
            let out = a.need("out")?.to_string();
            #[cfg(windows)]
            if let Target::Disk(n) = &t {
                match win::disks_of_path(&out) {
                    Some(d) if d.contains(n) => return Err(Fail::new("same_disk", "salve os arquivos recuperados em OUTRO disco, nunca no que está sendo varrido")),
                    Some(_) => {}
                    None => return Err(Fail::new("same_disk_unknown", "não foi possível confirmar em qual disco os arquivos seriam salvos; escolha uma pasta numa unidade local")),
                }
            }
            let ss = open(a, "target-id", &t, false)?.sector_size() as u64;
            let opts = carve::CarveOpts {
                types: a.get("types").map(|s| s.split(',').map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty()).collect()).unwrap_or_default(),
                max_bytes: a.num("max-mb")?.map(|m| (m.max(1) as u64) << 20),
                start: a.num("start-lba")?.unwrap_or(0).max(0) as u64 * ss,
                end: a.num("end-lba")?.map(|e| e.max(0) as u64 * ss),
                max_files: a.num("max-files")?.unwrap_or(100_000).max(1) as u64,
                skip_embedded: !a.flag("keep-embedded"),
                sector_override: a.sector()?,
            };
            carve::carve(&t, &out, &opts, prog)
        }
        "" | "help" => Ok(json!({ "commands": ["list-drives", "inspect", "probe-lock", "read-sector", "write-sector", "restore-gpt", "scan-vbr", "rebuild-mbr", "set-active", "backup-table", "restore-backup", "clone", "verify", "hash", "surface-test", "carve"] })),
        other => Err(Fail::new("bad_args", format!("comando desconhecido: {other}"))),
    }
}

const STREAMING: &[&str] = &["clone", "verify", "hash", "surface-test", "carve", "scan-vbr", "rebuild-mbr"];

pub fn is_streaming(cmd: &str) -> bool {
    STREAMING.contains(&cmd)
}

/// Runs one command line. Progress events go to `sink`; the result is `(exit code, final JSON)`.
/// Cancellation is one global flag, so the caller runs one long command at a time.
pub fn execute(argv: &[String], sink: Sink) -> (i32, Value) {
    let a = Args::parse(argv);
    #[cfg(windows)]
    win::set_force_dismount(a.flag("force-dismount"));
    let streaming = is_streaming(&a.cmd);
    if streaming {
        util::reset_cancel();
    }
    let mut prog = if streaming && !a.flag("quiet") { Progress::to(sink) } else { Progress::silent() };
    let (code, mut out) = match run(&a, &mut prog) {
        Ok(mut v) => {
            if let Some(o) = v.as_object_mut() {
                o.insert("ok".into(), json!(true));
            }
            (0, v)
        }
        Err(f) => {
            let mut v = json!({ "ok": false, "code": f.code, "error": f.msg });
            if let Some(b) = f.backup {
                v["backup_file"] = json!(b);
            }
            (1, v)
        }
    };
    if streaming {
        out["event"] = json!("done");
    }
    (code, out)
}
