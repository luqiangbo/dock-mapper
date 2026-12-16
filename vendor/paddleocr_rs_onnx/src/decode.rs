use log::warn;

/// Paddle 字典不含 CTC blank；使用空格的模型另有末尾 space 类。
/// 仅在模型明确多出一个类别时补齐，其他不匹配立即报错。
pub(crate) fn character_keys(
    dictionary: &str,
    model_classes: usize,
) -> Result<Vec<String>, crate::PaddleOcrError> {
    let mut keys: Vec<String> = dictionary.lines().map(str::to_owned).collect();
    if model_classes == keys.len() + 2 {
        keys.push(" ".into());
    }
    if model_classes > 0 && keys.len() + 1 != model_classes {
        return Err(crate::PaddleOcrError::Decoding {
            message: format!(
                "character dictionary has {} entries plus blank, but recognition model has {model_classes} classes",
                keys.len()
            ),
        });
    }
    Ok(keys)
}

/// Result of CTC decoding containing the recognized text and confidence score.
///
/// Produced by the CTC greedy decoder from raw model output probabilities.
///
/// # Example
///
/// ```ignore
/// // Typically obtained from OcrEngine::recognize_text
/// let decoded = engine.recognize_text(&image, &region)?;
/// println!("Text: {}, Score: {:.2}", decoded.text, decoded.score);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone)]
pub struct DecodedText {
    /// The decoded text string.
    pub text: String,
    /// Average confidence score of the recognized characters in `[0.0, 1.0]`.
    pub score: f32,
}

/// CTC (Connectionist Temporal Classification) greedy decoder.
///
/// Decodes the raw probability output from the recognition model into text by:
/// 1. Taking the argmax at each timestep
/// 2. Collapsing repeated characters
/// 3. Removing the blank token (index 0)
/// 4. Computing the average confidence of kept characters
///
/// # Arguments
///
/// * `probs` — Model output probabilities, shape `[timesteps, num_classes]`.
///   Each inner vector is the softmax output for one timestep.
/// * `keys` — Character dictionary, one character per element. Index 0 is
///   reserved for the blank token; `keys[0]` maps to class index 1.
///
/// # Returns
///
/// A [`DecodedText`] with the recognized text and average confidence score.
///
/// # Example
///
/// ```ignore
/// use paddleocr_rs_onnx::decode::ctc_decode;
///
/// // Simulated model output: 3 timesteps, 5 classes (blank + 4 chars)
/// let probs = vec![
///     vec![0.1, 0.7, 0.1, 0.05, 0.05],  // timestep 0 -> 'H'
///     vec![0.05, 0.05, 0.8, 0.05, 0.05], // timestep 1 -> 'i'
///     vec![0.9, 0.02, 0.02, 0.03, 0.03], // timestep 2 -> blank
/// ];
/// let keys = vec!["H".into(), "i".into(), "!".into(), "x".into()];
/// let result = ctc_decode(&probs, &keys);
/// assert_eq!(result.text, "Hi");
/// ```
pub fn ctc_decode(probs: &[Vec<f32>], keys: &[String]) -> DecodedText {
    let blank_idx = 0;
    let mut text = String::new();
    let mut prev_char_idx = blank_idx;
    let mut dropped = 0u32;
    let mut max_dropped_idx = 0;
    let mut confidences = Vec::new();

    for timestep in probs {
        let (max_idx, max_prob) = timestep
            .iter()
            .copied()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
            .unwrap_or((blank_idx, 0.0));

        if max_idx != blank_idx && max_idx != prev_char_idx {
            let keys_idx = max_idx - 1;
            if let Some(token) = keys.get(keys_idx) {
                text.push_str(token);
                confidences.push(max_prob);
            } else {
                dropped += 1;
                max_dropped_idx = max_dropped_idx.max(max_idx);
            }
        }
        prev_char_idx = max_idx;
    }

    if dropped > 0 {
        warn!(
            "[ctc_decode] dropped {} out-of-range indices (keys: {}, max dropped class: {}).",
            dropped,
            keys.len(),
            max_dropped_idx,
        );
    }

    let score = if confidences.is_empty() {
        0.0
    } else {
        confidences.iter().sum::<f32>() / confidences.len() as f32
    };

    DecodedText { text, score }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_dictionary_matches_recognition_classes_with_space() {
        let dictionary = include_str!("../../../resources/ocr/ppocr_keys_v6_small.txt");
        let keys = character_keys(dictionary, 18_710).unwrap();
        assert_eq!(keys.len(), 18_709);
        assert_eq!(keys.last().unwrap(), " ");
        let mut space = vec![0.0; 18_710];
        space[18_709] = 1.0;
        assert_eq!(ctc_decode(&[space], &keys).text, " ");
    }

    #[test]
    fn ctc_preserves_spaces_and_collapses_repeats_around_blank() {
        let keys = character_keys("A\r\nB\r\n", 4).unwrap();
        let logits: Vec<_> = [1, 1, 3, 3, 2, 0, 2]
            .into_iter()
            .map(|index| {
                let mut timestep = vec![0.0; 4];
                timestep[index] = 1.0;
                timestep
            })
            .collect();
        let decoded = ctc_decode(&logits, &keys);
        assert_eq!(decoded.text, "A BB");
        assert_eq!(decoded.score, 1.0);
    }

    #[test]
    fn dictionary_alignment_does_not_duplicate_space_or_hide_wrong_models() {
        assert_eq!(character_keys("A\n \n", 3).unwrap(), ["A", " "]);
        assert_eq!(character_keys("A\nB\n", 3).unwrap(), ["A", "B"]);
        assert!(character_keys("A\nB\n", 6).is_err());
        assert!(character_keys("A\nB\n", 2).is_err());
    }
}
