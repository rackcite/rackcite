//! GPU catalog verified 2026-12-24 against RunPod GraphQL `gpuTypes` and the
//! Vast.ai bundles API. Only mappings present here are queried live; prices are
//! never synthesized from catalog entries.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuVariant {
    pub gpu: &'static str,
    pub variant: &'static str,
    pub memory_gb: u32,
    pub runpod_id: Option<&'static str>,
    pub vast_name: Option<&'static str>,
}

pub const CATALOG: &[GpuVariant] = &[
    GpuVariant { gpu: "MI300X", variant: "OAM", memory_gb: 192, runpod_id: Some("AMD Instinct MI300X OAM"), vast_name: None },
    GpuVariant { gpu: "MI350X", variant: "OAM", memory_gb: 294, runpod_id: Some("AMD Instinct MI350 OAM"), vast_name: None },
    GpuVariant { gpu: "A100", variant: "PCIe-80GB", memory_gb: 80, runpod_id: Some("NVIDIA A100 80GB PCIe"), vast_name: Some("A100 PCIE") },
    GpuVariant { gpu: "A100", variant: "SXM-40GB", memory_gb: 40, runpod_id: Some("NVIDIA A100-SXM4-40GB"), vast_name: Some("A100 SXM4") },
    GpuVariant { gpu: "A100", variant: "SXM-80GB", memory_gb: 80, runpod_id: Some("NVIDIA A100-SXM4-80GB"), vast_name: Some("A100 SXM4") },
    GpuVariant { gpu: "A100", variant: "PCIe-40GB", memory_gb: 40, runpod_id: None, vast_name: None },
    GpuVariant { gpu: "A40", variant: "standard", memory_gb: 48, runpod_id: Some("NVIDIA A40"), vast_name: Some("A40") },
    GpuVariant { gpu: "B200", variant: "SXM", memory_gb: 180, runpod_id: Some("NVIDIA B200"), vast_name: Some("B200") },
    GpuVariant { gpu: "B300", variant: "SXM6-AC", memory_gb: 288, runpod_id: Some("NVIDIA B300 SXM6 AC"), vast_name: None },
    GpuVariant { gpu: "B300", variant: "SXM6-PC", memory_gb: 288, runpod_id: Some("NVIDIA B300 SXM6 PC"), vast_name: None },
    GpuVariant { gpu: "RTX3070", variant: "standard", memory_gb: 8, runpod_id: Some("NVIDIA GeForce RTX 3070"), vast_name: Some("RTX 3070") },
    GpuVariant { gpu: "RTX3080", variant: "standard", memory_gb: 10, runpod_id: Some("NVIDIA GeForce RTX 3080"), vast_name: Some("RTX 3080") },
    GpuVariant { gpu: "RTX3080Ti", variant: "standard", memory_gb: 12, runpod_id: Some("NVIDIA GeForce RTX 3080 Ti"), vast_name: Some("RTX 3080 Ti") },
    GpuVariant { gpu: "RTX3090", variant: "standard", memory_gb: 24, runpod_id: Some("NVIDIA GeForce RTX 3090"), vast_name: Some("RTX 3090") },
    GpuVariant { gpu: "RTX3090Ti", variant: "standard", memory_gb: 24, runpod_id: Some("NVIDIA GeForce RTX 3090 Ti"), vast_name: Some("RTX 3090 Ti") },
    GpuVariant { gpu: "RTX4070Ti", variant: "standard", memory_gb: 12, runpod_id: Some("NVIDIA GeForce RTX 4070 Ti"), vast_name: Some("RTX 4070 Ti") },
    GpuVariant { gpu: "RTX4080", variant: "standard", memory_gb: 16, runpod_id: Some("NVIDIA GeForce RTX 4080"), vast_name: Some("RTX 4080") },
    GpuVariant { gpu: "RTX4080SUPER", variant: "standard", memory_gb: 16, runpod_id: Some("NVIDIA GeForce RTX 4080 SUPER"), vast_name: Some("RTX 4080S") },
    GpuVariant { gpu: "RTX4090", variant: "standard", memory_gb: 24, runpod_id: Some("NVIDIA GeForce RTX 4090"), vast_name: Some("RTX 4090") },
    GpuVariant { gpu: "RTX5080", variant: "standard", memory_gb: 16, runpod_id: Some("NVIDIA GeForce RTX 5080"), vast_name: Some("RTX 5080") },
    GpuVariant { gpu: "RTX5090", variant: "standard", memory_gb: 32, runpod_id: Some("NVIDIA GeForce RTX 5090"), vast_name: Some("RTX 5090") },
    GpuVariant { gpu: "H100", variant: "SXM", memory_gb: 80, runpod_id: Some("NVIDIA H100 80GB HBM3"), vast_name: Some("H100 SXM") },
    GpuVariant { gpu: "H100", variant: "NVL", memory_gb: 94, runpod_id: Some("NVIDIA H100 NVL"), vast_name: None },
    GpuVariant { gpu: "H100", variant: "PCIe", memory_gb: 80, runpod_id: Some("NVIDIA H100 PCIe"), vast_name: Some("H100 PCIE") },
    GpuVariant { gpu: "H200", variant: "SXM", memory_gb: 141, runpod_id: Some("NVIDIA H200"), vast_name: Some("H200") },
    GpuVariant { gpu: "H200", variant: "NVL", memory_gb: 143, runpod_id: Some("NVIDIA H200 NVL"), vast_name: None },
    GpuVariant { gpu: "L4", variant: "standard", memory_gb: 24, runpod_id: Some("NVIDIA L4"), vast_name: Some("L4") },
    GpuVariant { gpu: "L40", variant: "standard", memory_gb: 48, runpod_id: Some("NVIDIA L40"), vast_name: Some("L40") },
    GpuVariant { gpu: "L40S", variant: "standard", memory_gb: 48, runpod_id: Some("NVIDIA L40S"), vast_name: Some("L40S") },
    GpuVariant { gpu: "RTX2000Ada", variant: "standard", memory_gb: 16, runpod_id: Some("NVIDIA RTX 2000 Ada Generation"), vast_name: Some("RTX 2000Ada") },
    GpuVariant { gpu: "RTX4000Ada", variant: "standard", memory_gb: 20, runpod_id: Some("NVIDIA RTX 4000 Ada Generation"), vast_name: Some("RTX 4000Ada") },
    GpuVariant { gpu: "RTX5000Ada", variant: "standard", memory_gb: 32, runpod_id: Some("NVIDIA RTX 5000 Ada Generation"), vast_name: Some("RTX 5000Ada") },
    GpuVariant { gpu: "RTX6000Ada", variant: "standard", memory_gb: 48, runpod_id: Some("NVIDIA RTX 6000 Ada Generation"), vast_name: Some("RTX 6000Ada") },
    GpuVariant { gpu: "RTXA4000", variant: "standard", memory_gb: 16, runpod_id: Some("NVIDIA RTX A4000"), vast_name: Some("RTX A4000") },
    GpuVariant { gpu: "RTXA4500", variant: "standard", memory_gb: 20, runpod_id: Some("NVIDIA RTX A4500"), vast_name: Some("RTX A4500") },
    GpuVariant { gpu: "RTXA5000", variant: "standard", memory_gb: 24, runpod_id: Some("NVIDIA RTX A5000"), vast_name: Some("RTX A5000") },
    GpuVariant { gpu: "RTXA6000", variant: "standard", memory_gb: 48, runpod_id: Some("NVIDIA RTX A6000"), vast_name: Some("RTX A6000") },
    GpuVariant { gpu: "RTXPRO4000", variant: "standard", memory_gb: 24, runpod_id: Some("NVIDIA RTX PRO 4000 Blackwell"), vast_name: Some("RTX PRO 4000") },
    GpuVariant { gpu: "RTXPRO4500", variant: "standard", memory_gb: 32, runpod_id: Some("NVIDIA RTX PRO 4500 Blackwell"), vast_name: Some("RTX PRO 4500") },
    GpuVariant { gpu: "RTXPRO4500SE", variant: "standard", memory_gb: 32, runpod_id: Some("NVIDIA RTX PRO 4500 Blackwell Server Edition"), vast_name: None },
    GpuVariant { gpu: "RTXPRO5000", variant: "standard", memory_gb: 48, runpod_id: Some("NVIDIA RTX PRO 5000 Blackwell"), vast_name: Some("RTX PRO 5000") },
    GpuVariant { gpu: "RTXPRO6000", variant: "MaxQ-96GB", memory_gb: 96, runpod_id: Some("NVIDIA RTX PRO 6000 Blackwell Max-Q Workstation Edition"), vast_name: None },
    GpuVariant { gpu: "RTXPRO6000", variant: "Server-96GB", memory_gb: 96, runpod_id: Some("NVIDIA RTX PRO 6000 Blackwell Server Edition"), vast_name: None },
    GpuVariant { gpu: "RTXPRO6000", variant: "MIG-24GB", memory_gb: 24, runpod_id: Some("NVIDIA RTX PRO 6000 Blackwell Server Edition MIG 1g.24gb"), vast_name: None },
    GpuVariant { gpu: "RTXPRO6000", variant: "MIG-48GB", memory_gb: 48, runpod_id: Some("NVIDIA RTX PRO 6000 Blackwell Server Edition MIG 2g.48gb"), vast_name: None },
    GpuVariant { gpu: "RTXPRO6000", variant: "Workstation-96GB", memory_gb: 96, runpod_id: Some("NVIDIA RTX PRO 6000 Blackwell Workstation Edition"), vast_name: None },
    GpuVariant { gpu: "V100", variant: "SXM2-16GB", memory_gb: 16, runpod_id: Some("Tesla V100-SXM2-16GB"), vast_name: None },
    GpuVariant { gpu: "GH200", variant: "standard", memory_gb: 96, runpod_id: None, vast_name: None },
    GpuVariant { gpu: "A10", variant: "standard", memory_gb: 24, runpod_id: None, vast_name: None },
    GpuVariant { gpu: "QuadroRTX6000", variant: "standard", memory_gb: 24, runpod_id: None, vast_name: Some("Q RTX 6000") },
];

/// Uppercase and strip spaces, hyphens, and underscores for fuzzy lookup.
pub fn normalize_key(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_'))
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub fn lookup_gpu(raw: &str) -> Option<&'static str> {
    let key = normalize_key(raw);
    if key.is_empty() {
        return None;
    }
    CATALOG
        .iter()
        .find(|e| normalize_key(e.gpu) == key)
        .map(|e| e.gpu)
}

pub fn variants_for(gpu: &str) -> Vec<&'static GpuVariant> {
    let Some(canonical) = lookup_gpu(gpu) else {
        return Vec::new();
    };
    CATALOG.iter().filter(|e| e.gpu == canonical).collect()
}

pub fn lookup_variant(gpu: &str, raw: &str) -> Option<&'static GpuVariant> {
    let key = normalize_key(raw);
    if key.is_empty() {
        return None;
    }
    variants_for(gpu)
        .into_iter()
        .find(|e| normalize_key(e.variant) == key)
}

/// First catalog entry for the GPU (H100 defaults to SXM).
pub fn default_variant(gpu: &str) -> Option<&'static GpuVariant> {
    variants_for(gpu).into_iter().next()
}

pub fn gpu_list() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for entry in CATALOG {
        if !out.contains(&entry.gpu) {
            out.push(entry.gpu);
        }
    }
    out
}

/// (unique GPU count, total variant count) for UI and API copy.
pub fn catalog_count() -> (usize, usize) {
    (gpu_list().len(), CATALOG.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn catalog_entries_are_unique_and_cover_required_gpus() {
        let mut seen = HashSet::new();
        for entry in CATALOG {
            assert!(seen.insert((entry.gpu, entry.variant)), "duplicate {} {}", entry.gpu, entry.variant);
            assert!(entry.memory_gb > 0);
            assert!(entry.runpod_id.is_some() || entry.vast_name.is_some() || matches!(entry.gpu, "GH200" | "A10" | "A100"));
        }
        let gpus = gpu_list();
        for required in ["H200", "B200", "A100", "RTX4090", "H100"] {
            assert!(gpus.contains(&required), "missing {required}");
        }
        assert_eq!(gpus.len(), 39);
        assert_eq!(CATALOG.len(), 50);
        assert_eq!(catalog_count(), (39, 50));
    }

    #[test]
    fn lookup_normalization_and_defaults_work() {
        assert_eq!(lookup_gpu("rtx 4090"), Some("RTX4090"));
        assert_eq!(lookup_gpu("RTX-4090"), Some("RTX4090"));
        assert_eq!(lookup_gpu("h100"), Some("H100"));
        assert_eq!(lookup_gpu("NOPE"), None);
        assert_eq!(lookup_gpu("  "), None);

        let v = lookup_variant("A100", "sxm-80gb").unwrap();
        assert_eq!(v.variant, "SXM-80GB");
        assert_eq!(lookup_variant("RTX4090", "STANDARD").unwrap().gpu, "RTX4090");
        assert!(lookup_variant("RTX4090", "SXM").is_none());

        assert_eq!(default_variant("H100").unwrap().variant, "SXM");
        assert_eq!(default_variant("A100").unwrap().variant, "PCIe-80GB");
        assert_eq!(default_variant("RTX4090").unwrap().variant, "standard");
        assert_eq!(variants_for("H100").len(), 3);
        assert!(variants_for("NOPE").is_empty());
    }
}
