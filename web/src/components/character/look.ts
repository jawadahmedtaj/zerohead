import type { BotColor, BotLook, BotShape } from "../../api/types";

/** Every body and colour a bot can have, in the order the choice shows them. */
export const SHAPES: readonly { id: BotShape; label: string }[] = [
  { id: "puff", label: "Puff" },
  { id: "bear", label: "Bear" },
  { id: "cat", label: "Cat" },
  { id: "bunny", label: "Bunny" },
  { id: "cloud", label: "Cloud" },
  { id: "ghost", label: "Ghost" },
  { id: "loaf", label: "Loaf" },
  { id: "drop", label: "Drop" },
];

/** Hue, saturation and lightness of the fur. These belong to the characters and are no state. */
export const FUR: Record<BotColor, readonly [number, number, number]> = {
  coral: [8, 82, 63],
  tangerine: [27, 90, 58],
  honey: [43, 88, 60],
  moss: [140, 38, 52],
  lagoon: [178, 52, 46],
  sky: [212, 85, 62],
  violet: [260, 72, 68],
  pink: [334, 78, 69],
  cream: [36, 45, 88],
  ash: [225, 9, 48],
};

export const COLORS: readonly { id: BotColor; label: string }[] = [
  { id: "coral", label: "Coral" },
  { id: "tangerine", label: "Tangerine" },
  { id: "honey", label: "Honey" },
  { id: "moss", label: "Moss" },
  { id: "lagoon", label: "Lagoon" },
  { id: "sky", label: "Sky" },
  { id: "violet", label: "Violet" },
  { id: "pink", label: "Pink" },
  { id: "cream", label: "Cream" },
  { id: "ash", label: "Ash" },
];

/** The look of a bot whose owner chose none: always the same one for the same ID. */
export function lookOf(id: string): BotLook {
  let hash = 2166136261;
  for (let i = 0; i < id.length; i++) hash = Math.imul(hash ^ id.charCodeAt(i), 16777619);
  hash = Math.imul(hash ^ (hash >>> 15), 2246822507) >>> 0;
  return {
    shape: SHAPES[hash % SHAPES.length]!.id,
    color: COLORS[Math.floor(hash / SHAPES.length) % COLORS.length]!.id,
  };
}
