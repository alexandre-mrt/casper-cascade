/**
 * NoNodeBanner — DESIGN.md: 'slim amber strip "No Casper node connected —
 * read-only" when RPC is unreachable. App must never white-screen.'
 */
export interface NoNodeBannerProps {
  readonly visible: boolean;
  readonly nodeUrl: string;
}

export function NoNodeBanner({ visible, nodeUrl }: NoNodeBannerProps): JSX.Element | null {
  if (!visible) return null;
  return (
    <div className="no-node-banner" role="status">
      <div className="no-node-banner-inner">
        <span className="no-node-dot" aria-hidden="true" />
        <span>
          No Casper node connected — read-only demo data
          <span className="text-muted">
            {' '}
            (<span className="num">{nodeUrl}</span> unreachable)
          </span>
        </span>
      </div>
    </div>
  );
}
