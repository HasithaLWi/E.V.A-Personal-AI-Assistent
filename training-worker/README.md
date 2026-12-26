# E.V.A. Cloud QLoRA Training Worker

This isolated Python folder is meant to run on a **Cloud GPU** (Google Colab, Kaggle, or RunPod) — keeping PyTorch/CUDA completely off your local Windows PC and `C:` drive.

## Workflow
1. **Export approved examples locally:**
   ```powershell
   e:\E.V.A\target\debug\eva.exe training export
   ```
   This writes `D:\PersonalAI\Brain\Memory\training_dataset.jsonl` (only approved, user-reviewed rows).
2. **Upload & train on Cloud GPU:**
   ```bash
   pip install -r requirements.txt
   python prepare_dataset.py training_dataset.jsonl prepared
   python train_lora.py --base-model Qwen/Qwen3-1.7B --train-file prepared/train.jsonl --output-dir out/eva-lora-v1
   ```
3. **Convert PEFT LoRA → GGUF LoRA (using `llama.cpp`):**
   ```bash
   python /path/to/llama.cpp/convert_lora_to_gguf.py out/eva-lora-v1 --outfile eva-lora-v1.gguf
   ```
4. **Download to `D:\PersonalAI\Models\Adapters\` and register/activate:**
   ```powershell
   e:\E.V.A\target\debug\eva.exe model register v1.0 "D:\PersonalAI\Models\Adapters\eva-lora-v1.gguf" --score 0.90 --notes "First QLoRA run"
   e:\E.V.A\target\debug\eva.exe model activate v1.0
   ```
   `start-brain.cmd` automatically detects `D:\PersonalAI\Models\Adapters\active-adapter.txt` and attaches `--lora <adapter.gguf>` on launch.
5. **Rollback anytime:** `eva model activate <previous_version>` (or delete `active-adapter.txt` to revert to the base model).
