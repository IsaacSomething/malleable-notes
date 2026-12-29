// The headline as SVG lettering: each word's outline is traced and then filled, and the last
// word keeps changing. Screen readers still get the tagline as written.
import { animate, stagger, utils } from 'animejs';
import { TAGLINE, TAGLINE_ENDINGS } from './content';
import { el } from './dom';

const SVG = 'http://www.w3.org/2000/svg';

/**
 * A word drawn in SVG over an unseen copy of itself, which gives it its place in the line.
 * `room` is every word this spot may hold, so that a longer one never moves the heading.
 */
function word(text: string, room = [text]) {
  const box = el('span', 'word');
  box.setAttribute('aria-hidden', 'true');
  const art = document.createElementNS(SVG, 'svg');
  art.setAttribute('class', 'ink');
  const ink = document.createElementNS(SVG, 'text');
  ink.setAttribute('y', '1');
  ink.textContent = text;
  art.append(ink);
  const space = el('span', 'room');
  for (const each of room) space.appendChild(el('span')).dataset.word = each;
  box.append(art, space);
  return { box, ink };
}

/** Longer than the outline of any one letter, so a single dash can cover it. */
const outline = (ink: Element) => parseFloat(getComputedStyle(ink).fontSize) * 4;

/** Traces the outlines, then fills them. */
function draw(inks: SVGTextElement[], gap = 0) {
  const length = outline(inks[0]);
  utils.set(inks, { strokeDasharray: length, strokeDashoffset: length, strokeOpacity: 1, fillOpacity: 0 });
  animate(inks, { strokeDashoffset: 0, delay: stagger(gap, { start: 100 }), duration: 1100, ease: 'inOut(2)' });
  return animate(inks, {
    fillOpacity: 1,
    strokeOpacity: 0,
    delay: stagger(gap, { start: 850 }),
    duration: 500,
    ease: 'inOut(2)',
  });
}

export async function inkHeadline(heading: HTMLElement) {
  const words = TAGLINE.split(' ');
  const endings = TAGLINE_ENDINGS.map((ending) => `${ending}.`);
  const drawn = words.map((text, i) => word(text, i === words.length - 1 ? endings : [text]));
  heading.setAttribute('aria-label', TAGLINE);
  // The break before "reshape" is set here: left to balance it, Firefox carries "can" down too.
  heading.replaceChildren(...drawn.flatMap(({ box }, i) => [words[i] === 'reshape' ? el('br') : '', box, ' ']));
  const inks = drawn.map(({ ink }) => ink);
  await draw(inks, 100);

  // Then the last word takes turns: it empties, its outline unwinds, and the next one is drawn.
  const last = inks[inks.length - 1];
  for (let i = 1; ; i = (i + 1) % endings.length) {
    await animate(last, { fillOpacity: 0, strokeOpacity: 1, delay: 1800, duration: 250, ease: 'in(2)' });
    await animate(last, { strokeDashoffset: outline(last), duration: 450, ease: 'in(2)' });
    last.textContent = endings[i];
    await draw([last]);
  }
}
