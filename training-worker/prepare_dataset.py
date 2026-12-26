"""Validates and prepares E.V.A. training_dataset.jsonl for Cloud QLoRA SFT."""
import json
import sys
from pathlib import Path


def prepare(input_path: Path, output_dir: Path) -> None:
    if not input_path.exists():
        raise FileNotFoundError(f"Dataset not found: {input_path}")
    output_dir.mkdir(parents=True, exist_ok=True)

    rows = []
    seen = set()
    for line in input_path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line:
            continue
        item = json.loads(line)
        instr = item.get("instruction", "").strip()
        expected = item.get("expected", {})
        if not instr or instr in seen:
            continue
        seen.add(instr)
        rows.append({
            "messages": [
                {"role": "system", "content": "You are E.V.A., a local Windows guardian."},
                {"role": "user", "content": instr},
                {"role": "assistant", "content": json.dumps(expected, ensure_ascii=False)},
            ]
        })

    split = max(1, int(len(rows) * 0.9))
    train_rows, eval_rows = rows[:split], rows[split:]
    (output_dir / "train.jsonl").write_text(
        "\n".join(json.dumps(r, ensure_ascii=False) for r in train_rows), encoding="utf-8"
    )
    (output_dir / "eval.jsonl").write_text(
        "\n".join(json.dumps(r, ensure_ascii=False) for r in eval_rows), encoding="utf-8"
    )
    print(f"Prepared {len(train_rows)} train and {len(eval_rows)} eval examples in {output_dir}")


if __name__ == "__main__":
    src = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("training_dataset.jsonl")
    dst = Path(sys.argv[2]) if len(sys.argv) > 2 else Path("prepared")
    prepare(src, dst)
