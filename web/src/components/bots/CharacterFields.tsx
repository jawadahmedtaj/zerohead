import { useId } from "react";
import type { BotAnswerLength, BotLook, BotTone, BotVoice } from "../../api/types";
import { Character } from "../character/Character";
import { COLORS, FUR, SHAPES } from "../character/look";
import type { Mood } from "../character/moods";
import { PickRow } from "../ticket";
import "./character.css";

/** How a bot looks: its character, a body and a colour. */
export function LookFields({
  look,
  onChange,
  mood = "idle",
  disabled,
}: {
  look: BotLook;
  onChange: (look: BotLook) => void;
  mood?: Mood;
  disabled?: boolean;
}) {
  const id = useId();
  return (
    <div className="look">
      <div className="look-stage">
        <Character look={look} mood={mood} />
      </div>
      <div className="look-choice">
        <fieldset disabled={disabled}>
          <legend>Shape</legend>
          <div className="look-shapes">
            {SHAPES.map((shape) => (
              <label key={shape.id} className="look-shape" title={shape.label}>
                <input
                  type="radio"
                  name={`${id}-shape`}
                  className="sr-only"
                  aria-label={shape.label}
                  checked={look.shape === shape.id}
                  onChange={() => onChange({ ...look, shape: shape.id })}
                />
                <Character look={{ shape: shape.id, color: look.color }} small />
              </label>
            ))}
          </div>
        </fieldset>
        <fieldset disabled={disabled}>
          <legend>Colour</legend>
          <div className="look-colors">
            {COLORS.map((color) => {
              const [hue, saturation, light] = FUR[color.id];
              return (
                <label key={color.id} className="look-color" title={color.label}>
                  <input
                    type="radio"
                    name={`${id}-color`}
                    className="sr-only"
                    aria-label={color.label}
                    checked={look.color === color.id}
                    onChange={() => onChange({ ...look, color: color.id })}
                  />
                  <span style={{ backgroundColor: `hsl(${hue} ${saturation}% ${light}%)` }} />
                </label>
              );
            })}
          </div>
        </fieldset>
      </div>
    </div>
  );
}

const TONES: readonly { id: BotTone; label: string }[] = [
  { id: "warm", label: "Warm" },
  { id: "cheerful", label: "Cheerful" },
  { id: "dry", label: "Dry humour" },
  { id: "direct", label: "Direct" },
];

export const toneLabel = (tone: BotTone | undefined) => TONES.find((one) => one.id === tone)?.label;

/** The choice of a tone alone, as a new bot asks for it. */
export function ToneRow({ tone, onChange, disabled }: {
  tone?: BotTone;
  onChange: (tone: BotTone | undefined) => void;
  disabled?: boolean;
}) {
  return (
    <PickRow
      label="How it talks"
      value={tone ?? ""}
      onChange={(event) => onChange((event.target.value || undefined) as BotTone | undefined)}
      disabled={disabled}
    >
      <option value="">Its own way</option>
      {TONES.map(({ id, label }) => (
        <option key={id} value={id}>{label}</option>
      ))}
    </PickRow>
  );
}

export function LengthRow({ length, onChange, disabled }: {
  length?: BotAnswerLength;
  onChange: (length: BotAnswerLength | undefined) => void;
  disabled?: boolean;
}) {
  return (
    <PickRow
      label="Its answers"
      value={length ?? ""}
      onChange={(event) => onChange((event.target.value || undefined) as BotAnswerLength | undefined)}
      disabled={disabled}
    >
      <option value="">As long as it thinks</option>
      <option value="short">Short</option>
      <option value="detailed">Detailed</option>
    </PickRow>
  );
}

/** The same answer in each tone, to hear the difference before it is saved. */
const SAYS: Record<BotTone, { short: string; detailed: string }> = {
  warm: {
    short: "It’s ready. I still need the price from you, whenever you have a minute.",
    detailed:
      "It’s ready, and I checked it on a phone and a computer so you don’t have to. One thing is left: the price on the last line. Tell me the number and I’ll put it in.",
  },
  cheerful: {
    short: "Ready! Just give me the price and it can go out!",
    detailed:
      "It’s ready and it looks great! I tried it on a phone and a computer, and both are happy. Just one gap: what price goes on the last line?",
  },
  dry: {
    short: "Ready. No price yet. A bold strategy.",
    detailed:
      "Ready. It works on a phone and a computer, which is more than most launch pages manage. It still has no price. That part is yours.",
  },
  direct: {
    short: "Ready. I need the price.",
    detailed: "Ready. Tested on a phone and a computer. Open: the price on the last line. Send me the number and I publish it.",
  },
};

export function sampleOf({ tone, length }: Pick<BotVoice, "tone" | "length">): string | null {
  return tone ? SAYS[tone][length ?? "short"] : null;
}

/** What its character shows beside the sample. */
export const TONE_MOOD: Record<BotTone, Mood> = { warm: "idle", cheerful: "done", dry: "think", direct: "listen" };
