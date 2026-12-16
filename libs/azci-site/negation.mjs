// The product text of a page says what the product does. This module finds the sentences that say what it does not do.
// A sentence that reports what happened in one request (an error line) is a fact of that request and is allowed by name.

import assert from "node:assert/strict";

const ENTITIES = { "&lt;": "<", "&gt;": ">", "&amp;": "&", "&quot;": '"', "&#39;": "'" };

// The words that make a sentence a statement about what a thing does not do.
export const NEGATION = /\b(?:does not|doesn't|do not|don't|never|cannot|can't|no longer|not|no|without|nothing|neither|nor)\b/i;

// The sentences of the text a reader sees: a command in a pre element is not prose, and a code element stands for one word.
export function sentences(html) {
  const text = html
    .replace(/<(script|style|pre)\b[\s\S]*?<\/\1>/gi, " ")
    .replace(/<code>[\s\S]*?<\/code>/gi, " X ")
    .replace(/<\/(p|li|h[1-6]|tr|header|footer|div|ul|section)>/gi, "\n")
    .replace(/<[^>]*>/g, " ")
    .replace(/&(?:lt|gt|amp|quot|#39);/g, (entity) => ENTITIES[entity]);
  return text
    .split(/\n+|(?<=[.!?:])\s+/)
    .map((line) => line.replace(/\s+/g, " ").replace(/:$/, "").trim())
    .filter(Boolean);
}

// The sentences of `texts` (name -> html or plain text) that hold a negation and are not in `allowed` (sentence -> reason).
export function negations(texts, allowed = {}) {
  const found = [];
  for (const [name, text] of Object.entries(texts)) {
    for (const sentence of sentences(text)) {
      if (NEGATION.test(sentence) && !Object.hasOwn(allowed, sentence)) found.push(`${name}: ${sentence}`);
    }
  }
  return found;
}

// Every entry of the allow list has a reason, and is used by one of the texts.
export function checkAllowed(texts, allowed) {
  for (const [sentence, reason] of Object.entries(allowed)) {
    assert.ok(reason.length > 10, `the allowed sentence has no reason: ${sentence}`);
    const used = Object.values(texts).some((text) => sentences(text).includes(sentence));
    assert.ok(used, `the allowed sentence is in no text: ${sentence}`);
  }
}
