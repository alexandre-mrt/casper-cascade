/**
 * TokenInput — amount field + token picker used by Swap and the liquidity /
 * lending action panels. Amounts render in JetBrains Mono + tabular-nums
 * (DESIGN.md type rule); the input is labelled for screen readers.
 */
import type { TokenInfo } from '../lib/demo';

export interface TokenInputProps {
  readonly id: string;
  readonly label: string;
  readonly amount: string;
  readonly onAmountChange: (value: string) => void;
  /** Selectable token list; a single-element list renders a fixed badge. */
  readonly tokens: readonly TokenInfo[];
  readonly selected: TokenInfo;
  readonly onSelectToken?: (symbol: string) => void;
  readonly readOnly?: boolean;
  readonly placeholder?: string;
}

export function TokenInput({
  id,
  label,
  amount,
  onAmountChange,
  tokens,
  selected,
  onSelectToken,
  readOnly = false,
  placeholder = '0.0',
}: TokenInputProps): JSX.Element {
  const selectable = tokens.length > 1 && onSelectToken !== undefined;
  return (
    <div className="field">
      <label className="field-label" htmlFor={id}>
        {label}
      </label>
      <div className="token-input">
        <input
          id={id}
          type="text"
          inputMode="decimal"
          autoComplete="off"
          spellCheck={false}
          placeholder={placeholder}
          value={amount}
          readOnly={readOnly}
          onChange={(event) => onAmountChange(event.target.value)}
        />
        {selectable ? (
          <select
            aria-label={`${label} token`}
            value={selected.symbol}
            onChange={(event) => onSelectToken(event.target.value)}
          >
            {tokens.map((token) => (
              <option key={token.symbol} value={token.symbol}>
                {token.symbol}
              </option>
            ))}
          </select>
        ) : (
          <span className="token-fixed">{selected.symbol}</span>
        )}
      </div>
    </div>
  );
}
