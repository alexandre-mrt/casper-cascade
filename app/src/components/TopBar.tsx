/**
 * TopBar — fixed top segmented control (DESIGN.md layout: "top segmented
 * control, keep it fixed"): brand, Swap/Pools/Lending tabs, HF chip slot,
 * wallet button. NavLink gives `aria-current="page"` for keyboard/AT users.
 */
import { NavLink } from 'react-router-dom';
import type { WalletState } from '../hooks/useWallet';
import { HealthFactorChip } from './HealthFactorChip';
import { WalletButton } from './WalletButton';

const TABS = [
  { to: '/', label: 'Swap' },
  { to: '/pools', label: 'Pools' },
  { to: '/lending', label: 'Lending' },
] as const;

export interface TopBarProps {
  readonly wallet: WalletState;
  readonly healthFactorWad: bigint | null;
  readonly csprMotes: bigint | null;
}

export function TopBar({ wallet, healthFactorWad, csprMotes }: TopBarProps): JSX.Element {
  return (
    <header className="topbar">
      <div className="topbar-inner">
        <span className="brand">
          <span className="brand-mark" aria-hidden="true" />
          CASCADE
        </span>
        <nav className="nav-tabs" aria-label="Main">
          {TABS.map((tab) => (
            <NavLink
              key={tab.to}
              to={tab.to}
              end={tab.to === '/'}
              className={({ isActive }) => (isActive ? 'nav-tab active' : 'nav-tab')}
            >
              {tab.label}
            </NavLink>
          ))}
        </nav>
        <div className="topbar-right">
          <HealthFactorChip healthFactorWad={healthFactorWad} />
          <WalletButton wallet={wallet} csprMotes={csprMotes} />
        </div>
      </div>
    </header>
  );
}
