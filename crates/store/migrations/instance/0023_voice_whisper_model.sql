-- Local whisper-cli GGML model path for install-level voice transcription (API level 61).
ALTER TABLE voice_config ADD COLUMN whisper_model_path TEXT;
