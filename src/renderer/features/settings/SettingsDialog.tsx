import { useEffect, useState } from 'react';
import type { Prefs } from '@shared/prefs';
import { envLabel, envSettingKey } from '@shared/types/env';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent } from '@/components/ui/dialog';
import { Switch } from '@/components/ui/switch';
import { api } from '@/lib/api';
import { copyText } from '@/lib/clipboard';
import { focusActiveSession } from '@/lib/focus';
import { tNow, useT } from '@/lib/i18n';
import { isMac, isWindows } from '@/lib/platform';
import { useUi } from '@/stores/ui';
import { useUpdate } from '@/stores/update';
import { playAlert } from '../attention/sound';
import { updateSummary } from '../update/summary';
import { blockProfiles } from '../launcher/actions';
import { TaskGateRow } from './TaskGateRow';

function Row({ label, hint, children }: { label: string; hint?: string; children: React.ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-4 border-b border-border/60 py-2.5">
      <div className="min-w-0">
        <div className="text-[13px]">{label}</div>
        {hint && <div className="text-[11px] text-fg-muted">{hint}</div>}
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

const field =
  'h-7 rounded-md border border-border bg-bg px-2 text-xs text-fg outline-none focus:border-accent/60';

export function SettingsDialog() {
  const t = useT();
  const open = useUi((s) => s.settingsOpen);
  const prefs = useUi((s) => s.prefs);
  const profiles = useUi((s) => s.profiles);
  const agents = useUi((s) => s.agents);
  const update = useUpdate((s) => s.status);
  const [agentPaths, setAgentPaths] = useState<Record<string, string>>(prefs.agentPaths);
  const [skills, setSkills] = useState<{ claude: string; codex: string; antigravity: string } | undefined>();
  const [agyHooks, setAgyHooks] = useState<Record<string, { enabled: boolean; outdated: boolean; available: boolean }>>({});

  useEffect(() => {
    if (!open) return;
    setAgentPaths(useUi.getState().prefs.agentPaths);
    const agyEnvs = useUi.getState().agents.find((a) => a.adapterId === 'antigravity')?.environments.filter((e) => !e.stopped && e.env.kind !== 'windows') ?? [];
    void api.agents.agentSkills('status').then(setSkills, () => undefined);
    for (const e of agyEnvs) {
      const k = envSettingKey(e.env);
      void api.agents.antigravityHooks(e.env, 'status').then((r) => setAgyHooks((m) => ({ ...m, [k]: r })), () => undefined);
    }
  }, [open, agents]);

  const save = async (patch: Partial<Prefs>) => {
    try {
      useUi.getState().setPrefs(await api.prefs.set(patch));
    } catch {
      /* invalid values are rejected by the main process; keep the previous setting */
    }
  };

  const num = (key: 'fontSize' | 'scrollback' | 'historyLimit', min: number, max: number) => (
    <input
      type="number"
      className={`${field} w-24`}
      defaultValue={prefs[key]}
      min={min}
      max={max}
      onBlur={(e) => {
        const v = Math.round(Number(e.target.value));
        if (Number.isFinite(v) && v >= min && v <= max) void save({ [key]: v });
        else e.target.value = String(prefs[key]);
      }}
    />
  );

  return (
    <Dialog open={open} onOpenChange={(o) => useUi.getState().openSettings(o)}>
      <DialogContent
        title={t('settings.title')}
        closeLabel={t('common.close')}
        onCloseAutoFocus={(e) => {
          e.preventDefault();
          focusActiveSession();
        }}
      >
        <Row label={t('settings.language')}>
          <select className={field} value={prefs.language} onChange={(e) => void save({ language: e.target.value as Prefs['language'] })}>
            <option value="auto">{t('settings.language.auto')}</option>
            <option value="en">English</option>
            <option value="th">ไทย</option>
          </select>
        </Row>
        <Row label={t('settings.theme')}>
          <select className={field} value={prefs.theme} onChange={(e) => void save({ theme: e.target.value as Prefs['theme'] })}>
            <option value="dark">{t('settings.theme.dark')}</option>
            <option value="light">{t('settings.theme.light')}</option>
          </select>
        </Row>
        <Row label={t('settings.uiScale')}>
          <select className={field} value={String(prefs.uiScale)} onChange={(e) => void save({ uiScale: Number(e.target.value) })}>
            {[0.9, 1, 1.1, 1.25, 1.5].map((v) => (
              <option key={v} value={String(v)}>
                {Math.round(v * 100)}%
              </option>
            ))}
          </select>
        </Row>
        <Row label={t('settings.fontSize')}>{num('fontSize', 9, 28)}</Row>
        <Row label={t('settings.cursorStyle')}>
          <select className={field} value={prefs.cursorStyle} onChange={(e) => void save({ cursorStyle: e.target.value as Prefs['cursorStyle'] })}>
            <option value="bar">{t('settings.cursorStyle.bar')}</option>
            <option value="block">{t('settings.cursorStyle.block')}</option>
            <option value="underline">{t('settings.cursorStyle.underline')}</option>
          </select>
        </Row>
        <Row label={t('settings.scrollback')} hint={t('settings.restartNote')}>
          {num('scrollback', 1000, 200000)}
        </Row>
        <Row label={t('settings.agentNormalBuffer')} hint={t('settings.agentNormalBuffer.hint')}>
          <Switch checked={prefs.agentNormalBuffer} onCheckedChange={(v) => void save({ agentNormalBuffer: v })} />
        </Row>
        <Row label={t('settings.backgroundDaemon')} hint={t('settings.backgroundDaemon.hint')}>
          <Switch checked={prefs.backgroundDaemon} onCheckedChange={(v) => void save({ backgroundDaemon: v })} />
        </Row>
        <Row label={t('settings.defaultProfile')}>
          <select
            className={`${field} max-w-[220px]`}
            value={prefs.defaultProfile ?? ''}
            onChange={(e) => void save({ defaultProfile: e.target.value || undefined } as Partial<Prefs>)}
          >
            <option value="">{t(isMac ? 'settings.defaultProfile.autoMac' : 'settings.defaultProfile.auto')}</option>
            {blockProfiles(profiles).map((p) => (
              <option key={p.id} value={p.id}>
                {p.label}
              </option>
            ))}
          </select>
        </Row>
        {isWindows && (
          <Row label={t('settings.conpty')} hint={t('settings.restartNote')}>
            <select className={field} value={prefs.conptyMode} onChange={(e) => void save({ conptyMode: e.target.value as Prefs['conptyMode'] })}>
              <option value="bundled">{t('settings.conpty.bundled')}</option>
              <option value="inbox">{t('settings.conpty.inbox')}</option>
            </select>
          </Row>
        )}
        <Row label={t('settings.osc52')}>
          <Switch checked={prefs.osc52} onCheckedChange={(v) => void save({ osc52: v })} />
        </Row>
        <Row label={t('settings.agentNotifications')}>
          <Switch checked={prefs.agentNotifications} onCheckedChange={(v) => void save({ agentNotifications: v })} />
        </Row>
        <Row label={t('settings.agentToast')}>
          <Switch checked={prefs.agentToast} onCheckedChange={(v) => void save({ agentToast: v })} />
        </Row>
        <Row label={t('settings.sound.attention')} hint={t('settings.sound.sub')}>
          <div className="flex items-center gap-2">
            <Button variant="outline" size="sm" data-testid="play-attention" onClick={() => playAlert('attention', true)}>{t('settings.sound.play')}</Button>
            <Switch checked={prefs.agentSoundAttention} aria-label={t('settings.sound.attention')} onCheckedChange={(v) => void save({ agentSoundAttention: v })} />
          </div>
        </Row>
        <Row label={t('settings.sound.done')} hint={t('settings.sound.sub')}>
          <div className="flex items-center gap-2">
            <Button variant="outline" size="sm" data-testid="play-done" onClick={() => playAlert('done', true)}>{t('settings.sound.play')}</Button>
            <Switch checked={prefs.agentSoundDone} aria-label={t('settings.sound.done')} onCheckedChange={(v) => void save({ agentSoundDone: v })} />
          </div>
        </Row>
        <Row label={t('settings.gitAutoFetch')}>
          <Switch checked={prefs.gitAutoFetch} onCheckedChange={(v) => void save({ gitAutoFetch: v })} />
        </Row>
        <Row label={t('settings.historyLimit')}>{num('historyLimit', 100, 200000)}</Row>
        <Row label={t('settings.history')}>
          <Button
            variant="outline"
            onClick={async () => {
              await api.history.clear();
              useUi.getState().toast(tNow('settings.historyCleared'));
            }}
          >
            {t('settings.clearHistory')}
          </Button>
        </Row>

        <div className="pb-1 pt-4 text-[11px] font-semibold uppercase tracking-wide text-fg-muted">{t('settings.updates')}</div>
        <Row label={t('update.current')} hint={updateSummary(t, update) || undefined}>
          <span className="font-mono text-xs" data-testid="settings-version">{update?.currentVersion ?? '–'}</span>
        </Row>
        <Row label={t('settings.updateAuto')}>
          <Switch
            checked={prefs.updates.autoCheck}
            onCheckedChange={(v) => void save({ updates: { ...prefs.updates, autoCheck: v } })}
            data-testid="settings-update-auto"
          />
        </Row>
        <Row label={t('settings.updateChannel')} hint={t('settings.updateChannelHint')}>
          <select
            className={field}
            value={update?.channel ?? 'stable'}
            onChange={(e) => void save({ updates: { ...prefs.updates, channel: e.target.value as 'beta' | 'stable' } })}
          >
            <option value="beta">{t('update.channel.beta')}</option>
            <option value="stable">{t('update.channel.stable')}</option>
          </select>
        </Row>
        <Row label={t('update.lastChecked')}>
          <span className="flex items-center gap-2 text-xs">
            {update?.lastCheckedAt ? new Date(update.lastCheckedAt).toLocaleString() : t('update.never')}
            <Button variant="outline" onClick={() => { useUpdate.getState().openDialog(true); void api.update.check(); }}>
              {t('update.checkNow')}
            </Button>
          </span>
        </Row>

        <div className="pb-1 pt-4 text-[11px] font-semibold uppercase tracking-wide text-fg-muted">{t('settings.agents')}</div>
        {agents.flatMap((a) =>
          a.environments
            .filter((e) => !e.stopped)
            .map((e) => {
              const envName = envLabel(e.env);
              const key = `${a.adapterId}:${envSettingKey(e.env)}`;
              return (
                <Row key={key} label={t('settings.agentPath', { agent: a.displayName, env: envName })} hint={t('settings.agentPathHint')}>
                  <input
                    className={`${field} w-56 font-mono`}
                    value={agentPaths[key] ?? ''}
                    placeholder={e.installation?.resolvedPath ?? ''}
                    onChange={(ev) => setAgentPaths({ ...agentPaths, [key]: ev.target.value })}
                    onBlur={() => {
                      const clean = Object.fromEntries(Object.entries(agentPaths).filter(([, v]) => v.trim()));
                      void save({ agentPaths: clean }).then(() => api.agents.detect(true).then((r) => useUi.getState().setAgents(r)));
                    }}
                  />
                </Row>
              );
            })
        )}

        {agents
          .find((a) => a.adapterId === 'antigravity')
          ?.environments.filter((e) => !e.stopped && e.env.kind !== 'windows')
          .map((e) => {
            const k = envSettingKey(e.env);
            const st = agyHooks[k];
            if (!st?.available) return null;
            const envName = envLabel(e.env);
            const toggle = async (action: 'enable' | 'disable') => {
              const r = await api.agents.antigravityHooks(e.env, action);
              setAgyHooks((m) => ({ ...m, [k]: r }));
              useUi.getState().toast(r.changed ? tNow(action === 'enable' ? 'agent.hooksEnabled' : 'agent.hooksDisabled') : tNow('agent.hooksEnableFailed'));
            };
            return (
              <Row key={`agy-hooks:${k}`} label={t('settings.antigravityHooks', { env: envName })} hint={t('settings.antigravityHooksHint')}>
                <div className="flex items-center gap-2">
                  {st.enabled && st.outdated && (
                    <Button variant="outline" onClick={() => void toggle('enable')}>
                      {t('settings.antigravityHooksUpdate')}
                    </Button>
                  )}
                  <Button variant="outline" onClick={() => void toggle(st.enabled ? 'disable' : 'enable')}>
                    {st.enabled ? t('settings.antigravityHooksDisable') : t('settings.antigravityHooksEnable')}
                  </Button>
                </div>
              </Row>
            );
          })}

        <TaskGateRow gates={prefs.taskGates} save={(taskGates) => void save({ taskGates })} />

        <Row label={t('settings.autoMerge')} hint={t('settings.autoMergeHint')}>
          <Switch checked={prefs.autoMergeWorktrees} onCheckedChange={(v) => void save({ autoMergeWorktrees: v })} />
        </Row>

        {skills && (
          <Row label={t('settings.agentSkills')} hint={t('settings.agentSkillsHint')}>
            <div className="flex flex-col items-end gap-1.5">
              <Switch
                checked={prefs.claudePluginAuto}
                onCheckedChange={(v) =>
                  void save({ claudePluginAuto: v }).then(async () => {
                    const r = await api.agents.agentSkills(v ? 'enable' : 'disable');
                    setSkills(r);
                    if (r.changed === false) useUi.getState().toast(tNow('settings.agentSkillsFailed'));
                  })
                }
              />
              {(['claude', 'codex', 'antigravity'] as const).map((who) => (
                <span key={who} data-testid={`skills-${who}`} className="text-[12px] text-fg-muted">
                  {t(`settings.agentSkills.${who}` as 'settings.agentSkills.claude')}: {t(`settings.agentSkills.state.${skills[who]}` as 'settings.agentSkills.state.installed')}
                </span>
              ))}
            </div>
          </Row>
        )}

        <div className="pt-4">
          <Button
            variant="outline"
            onClick={async () => {
              const d = await api.app.diagnostics();
              await copyText(JSON.stringify(d, null, 2));
              useUi.getState().toast(tNow('settings.diagnosticsCopied'));
            }}
          >
            {t('settings.diagnostics')}
          </Button>
          <Button
            variant="outline"
            className="ml-2"
            onClick={async () => {
              await copyText(await api.app.logTail());
              useUi.getState().toast(tNow('settings.logCopied'));
            }}
          >
            {t('settings.copyLog')}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
