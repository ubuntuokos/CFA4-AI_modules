# cfa4-ai-align

AI-F3 core (ADR-0008 F3; `docs/ai/modellvalasztas-091.md` 3.3 and 4): English subtitle timing by
CTC forced alignment. Pure Rust, no model, no runtime, no network.

- `normalize`: text to wav2vec2 tokens (numbers spelled out, punctuation dropped, source-word mapping kept)
- `ctc`: Viterbi forced alignment over the 20 ms emission matrix (bounded trellis, hostile input is an error)
- `lines`: Proposal (timed words, subtitle lines, low-confidence marks, no overlap), SRT script input, caption document output
- `window`: 30 s windows with 5 s overlap and shift-free stitching of their emissions
- `timemap`: source time to project time of a clip (reverse and frame-hold refused)
- `metrics`: the accuracy figures and provisional thresholds of the measurement plan

Not here (next F3 steps, they need the F2 ONNX worker): the model run (`wav2vec2-base-960h`, user-downloaded),
the 16 kHz resampling (`cfa4-audio-dsp`), long-form segmenting beyond `ctc::MAX_CELLS`, the
Analyse/Proposal/Preview/Apply engine commands and the Qt 6 panel.
The model weight (Apache-2.0) and LibriSpeech (CC BY 4.0) need attribution when the model is used.
