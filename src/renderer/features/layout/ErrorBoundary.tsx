import { Component, type ErrorInfo, type ReactNode } from 'react';
import { en } from '@shared/i18n/en';
import { Button } from '@/components/ui/button';
import { tNow } from '@/lib/i18n';

type CrashKey = 'crash.title' | 'crash.body' | 'crash.reload';

// The store may be what broke, so never let the fallback page depend on it.
function text(key: CrashKey): string {
  try {
    return tNow(key);
  } catch {
    return en[key];
  }
}

export class ErrorBoundary extends Component<{ children: ReactNode }, { error: Error | null }> {
  state: { error: Error | null } = { error: null };

  static getDerivedStateFromError(error: unknown) {
    return { error: error instanceof Error ? error : new Error(String(error)) };
  }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    console.error('Renderer crashed:', error, info.componentStack);
  }

  render() {
    const { error } = this.state;
    if (!error) return this.props.children;
    return (
      <div role="alert" className="flex h-screen flex-col bg-bg text-fg">
        <div className="drag h-9 shrink-0" />
        <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 px-6 text-center">
          <h1 className="text-base font-semibold">{text('crash.title')}</h1>
          <p className="max-w-md text-[13px] text-fg-muted">{text('crash.body')}</p>
          <p className="max-h-32 max-w-md overflow-auto break-words font-mono text-[11px] text-fg-muted">{error.message}</p>
          <Button variant="default" className="no-drag" onClick={() => window.location.reload()}>
            {text('crash.reload')}
          </Button>
        </div>
      </div>
    );
  }
}
