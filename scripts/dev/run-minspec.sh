#!/usr/bin/env bash
# CFA4 AI – parancs futtatása a referenciagép korlátai között.
# Két profil (István, 2026-11-07): ajánlott = 32 GB RAM, minimum = 16 GB RAM; mindkettő swap nélkül,
# 8 CPU-maggal és egyetlen 12 GB-os referencia-GPU-val.
# Referenciakártyák: NVIDIA RTX 3060 12 GB, valamint egy 12 GB-os AMD és egy 12 GB-os Intel kártya.
#
# Használat:  scripts/dev/run-minspec.sh <parancs> [argumentumok...]
#   pl.       scripts/dev/run-minspec.sh cargo test --release -p cfa4-ai-workers
#             CFA4_REF_VENDOR=amd CFA4_REF_GPU=0 scripts/dev/run-minspec.sh python -m pytest
#
# Felülírható környezeti változók:
#   CFA4_PROFILE     ajanlott | minimum (alap: ajanlott; 32G, illetve 16G RAM)
#   CFA4_MIN_RAM     (alap: a profil szerint; megadva felülírja a profilt)
#   CFA4_MIN_CPUS    (alap: 8)
#   CFA4_REF_VENDOR  nvidia | amd | intel (alap: nvidia)
#   CFA4_REF_GPU     a kártya indexe az adott gyártó saját számozásában.
#                    NVIDIA-n elhagyható: az első RTX 3060 legalább 12 GB-tal (nvidia-smi index).
#                    Ha nincs ilyen, a script a RTX A4000 16 GB-ot választja ideiglenes, "helyettesítő
#                    referenciaként" (István, 2026-12-28), amíg a 3060 meg nem érkezik; ezt a naplóba írja.
#                    A 3060 mindig elsőbbséget élvez. Az RTX A1000 csak kijelző, soha nem választható
#                    automatikusan.
#                    AMD-n és Intelen kötelező (AMD: rocm-smi, Intel: Level Zero szerinti fizikai index).
#   CFA4_REF_VK_DEVICE  a kártya PCI-azonosítója (vendor:device, pl. 1002:73df) a Vulkan/wgpu
#                    szűréshez. NVIDIA-n az nvidia-smi adja; AMD-n és Intelen add meg (lspci -nn).
#
# A Vulkan/wgpu-t (pl. a crates/gpu tesztjeit) a Mesa device-select rétege szűri
# (MESA_VK_DEVICE_SELECT). Ha a PCI-azonosító nem ismert, a burkoló figyelmeztet: ilyenkor
# a Vulkan-munka egy másik kártyát is választhat.
set -euo pipefail

PROFILE="${CFA4_PROFILE:-ajanlott}"
case "$PROFILE" in
  ajanlott) PROFILE_RAM=32G ;;
  minimum) PROFILE_RAM=16G ;;
  *)
    echo "Ismeretlen CFA4_PROFILE: $PROFILE (ajanlott | minimum)" >&2
    exit 64
    ;;
esac
MIN_RAM="${CFA4_MIN_RAM:-$PROFILE_RAM}"
MIN_CPUS="${CFA4_MIN_CPUS:-8}"
VENDOR="${CFA4_REF_VENDOR:-nvidia}"
REF_GPU="${CFA4_REF_GPU:-}"
VK_DEVICE="${CFA4_REF_VK_DEVICE:-}"

if [[ $# -eq 0 ]]; then
  echo "Használat: $0 <parancs> [argumentumok...]" >&2
  exit 64
fi

case "$VENDOR" in
  nvidia)
    NV_ROWS=""
    if command -v nvidia-smi >/dev/null 2>&1; then
      NV_ROWS=$(nvidia-smi --query-gpu=index,name,memory.total,pci.device_id --format=csv,noheader,nounits)
    elif [[ -z "$REF_GPU" ]]; then
      echo "Nincs nvidia-smi: add meg kézzel a kártyát (CFA4_REF_GPU=<index>)" >&2
      exit 2
    fi
    REF_NOTE=""
    if [[ -z "$REF_GPU" ]]; then
      REF_GPU=$(awk -F', *' '$2 ~ /3060/ && $3 >= 12000 { print $1; exit }' <<<"$NV_ROWS")
      if [[ -n "$REF_GPU" ]]; then
        REF_NOTE="referencia: RTX 3060 12 GB"
      else
        # Ideiglenes helyettesítő referencia: RTX A4000 16 GB (az A1000 kijelző, kihagyjuk).
        REF_GPU=$(awk -F', *' '$2 ~ /A4000/ && $3 >= 15000 { print $1; exit }' <<<"$NV_ROWS")
        if [[ -n "$REF_GPU" ]]; then
          REF_NOTE="HELYETTESÍTŐ referencia: RTX A4000 16 GB (nincs RTX 3060 12 GB; a VRAM nagyobb a 12 GB-os minimumnál, ezért a VRAM-eredmény nem minimum-bizonyíték)"
        fi
      fi
    else
      REF_NOTE="kézzel megadott kártya (CFA4_REF_GPU=$REF_GPU)"
    fi
    if [[ -n "$REF_GPU" ]]; then
      GPU_NAME=$(awk -F', *' -v i="$REF_GPU" '$1 == i { print $2 " " $3 " MiB"; exit }' <<<"$NV_ROWS")
      if [[ "$GPU_NAME" == *A1000* ]]; then
        echo "[minspec] FIGYELEM: az RTX A1000 csak kijelző, nem referenciakártya" >&2
      fi
      echo "[minspec] NVIDIA-kártya: index ${REF_GPU} (${GPU_NAME:-ismeretlen}); ${REF_NOTE}" >&2
    fi
    # pci.device_id alakja 0xDDDDVVVV (eszköz, gyártó), ebből vendor:device lesz.
    if [[ -z "$VK_DEVICE" && -n "$REF_GPU" ]]; then
      PCI_ID=$(awk -F', *' -v i="$REF_GPU" '$1 == i { print tolower($4); exit }' <<<"$NV_ROWS")
      if [[ "$PCI_ID" =~ ^0x([0-9a-f]{4})([0-9a-f]{4})$ ]]; then
        VK_DEVICE="${BASH_REMATCH[2]}:${BASH_REMATCH[1]}"
      fi
    fi
    # PCI_BUS_ID: a CUDA indexe így megegyezik az nvidia-smi indexével.
    GPU_ENV=(CUDA_DEVICE_ORDER=PCI_BUS_ID "CUDA_VISIBLE_DEVICES=$REF_GPU")
    ;;
  amd)
    GPU_ENV=("ROCR_VISIBLE_DEVICES=$REF_GPU" "HIP_VISIBLE_DEVICES=0" CUDA_VISIBLE_DEVICES=)
    ;;
  intel)
    # A ZE_AFFINITY_MASK csak a fizikai kártyát hagyja meg, és 0-ra számozza át,
    # ezért a SYCL-választónak az átszámozott indexet kell kapnia.
    GPU_ENV=("ZE_AFFINITY_MASK=$REF_GPU" "ONEAPI_DEVICE_SELECTOR=level_zero:0" CUDA_VISIBLE_DEVICES=)
    ;;
  *)
    echo "Ismeretlen CFA4_REF_VENDOR: $VENDOR (nvidia | amd | intel)" >&2
    exit 64
    ;;
esac

if [[ -z "$REF_GPU" ]]; then
  echo "Nincs megadva vagy nem található a referencia-GPU (nincs RTX 3060 12 GB, sem RTX A4000 16 GB). Nincs csendes tartalék: add meg kézzel: CFA4_REF_GPU=<index>" >&2
  exit 2
fi

if [[ -n "$VK_DEVICE" ]]; then
  if [[ ! "$VK_DEVICE" =~ ^[0-9a-f]{4}:[0-9a-f]{4}$ ]]; then
    echo "Hibás CFA4_REF_VK_DEVICE: $VK_DEVICE (vendor:device, pl. 10de:2503)" >&2
    exit 64
  fi
  GPU_ENV+=("MESA_VK_DEVICE_SELECT=$VK_DEVICE" MESA_VK_DEVICE_SELECT_FORCE_DEFAULT_DEVICE=1)
else
  echo "[minspec] FIGYELEM: a Vulkan/wgpu nincs a referenciakártyára szűrve (CFA4_REF_VK_DEVICE)" >&2
fi

LAST_CPU=$((MIN_CPUS - 1))
echo "[minspec] profil=${PROFILE}, RAM=${MIN_RAM} (swap nélkül), CPU=0-${LAST_CPU}, GPU=${VENDOR}:${REF_GPU}, Vulkan=${VK_DEVICE:-szűretlen}" >&2

# MemorySwapMax=0: a swap ne takarja el a memórianyomást.
# A cgroup memóriakorlátja a gyerekfolyamatokra (Python workerek) is vonatkozik.
# A VRAM-ot nem korlátozzuk: a 12 GB-os kártya maga a határ.
exec systemd-run --user --scope --quiet \
  -p MemoryMax="$MIN_RAM" -p MemorySwapMax=0 \
  -- taskset -c "0-${LAST_CPU}" \
  env "${GPU_ENV[@]}" \
  "$@"
