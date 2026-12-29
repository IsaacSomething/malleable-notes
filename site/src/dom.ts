// Small things both scripts need.

export const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)').matches;

/** An element whose content is only ever set as text, so typed words can't become markup. */
export function el<K extends keyof HTMLElementTagNameMap>(tag: K, className = '', text = '') {
  const node = document.createElement(tag);
  node.className = className;
  node.textContent = text;
  return node;
}
