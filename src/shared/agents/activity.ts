import { cleanAgentTopic } from './topic';

const baseName = (p: string): string => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

/**
 * What an agent is doing with one tool call, as a short label for the tab: the description the agent wrote for it, or the file it works on.
 * Never a command, file content or output.
 */
export function activityOf(tool: string, input: unknown): string | undefined {
  const i = (input && typeof input === 'object' ? input : {}) as Record<string, unknown>;
  const str = (k: string): string | undefined => (typeof i[k] === 'string' ? (i[k] as string) : undefined);
  let label: string | undefined;
  switch (tool) {
    case 'Bash':
    case 'Agent':
    case 'Task':
      label = str('description');
      break;
    case 'Edit':
    case 'Write':
    case 'Read':
    case 'NotebookEdit': {
      const f = str('file_path') ?? str('notebook_path');
      label = f ? `${tool} ${baseName(f)}` : undefined;
      break;
    }
    case 'TodoWrite': {
      const todos = Array.isArray(i['todos']) ? (i['todos'] as Record<string, unknown>[]) : [];
      const doing = todos.find((t) => t?.['status'] === 'in_progress');
      label = typeof doing?.['activeForm'] === 'string' ? (doing['activeForm'] as string) : undefined;
      break;
    }
    case 'run_command':
      label = str('toolSummary');
      break;
    case 'read_file':
    case 'view_file': {
      const f = str('Path') ?? str('AbsolutePath');
      label = f ? `Read ${baseName(f)}` : undefined;
      break;
    }
    case 'edit_file':
    case 'replace_file_content':
    case 'multi_replace_file_content': {
      const f = str('Path') ?? str('TargetFile');
      label = f ? `Edit ${baseName(f)}` : undefined;
      break;
    }
    case 'write_file':
    case 'write_to_file': {
      const f = str('Path') ?? str('TargetFile');
      label = f ? `Write ${baseName(f)}` : undefined;
      break;
    }
    case 'invoke_subagent':
      label = str('Role');
      break;
    case 'grep_search': {
      const q = str('Query');
      label = q ? `Search ${q}` : 'Search';
      break;
    }
    case 'find_by_name': {
      const p = str('Pattern');
      label = p ? `Find ${p}` : 'Find files';
      break;
    }
    case 'list_dir': {
      const d = str('DirectoryPath');
      label = d ? `List ${baseName(d)}` : 'List directory';
      break;
    }
    case 'search_web': {
      const q = str('query');
      label = q ? `Web ${q}` : 'Web search';
      break;
    }
    case 'run_workflow':
      label = str('Description');
      break;
    case 'ask_question':
      label = 'Asking question';
      break;
    case 'update_steps': {
      const steps = Array.isArray(i['steps']) ? (i['steps'] as Record<string, unknown>[]) : [];
      const active = steps.find((s) => s?.['status'] === 'in_progress');
      label = typeof active?.['title'] === 'string' ? (active['title'] as string) : undefined;
      break;
    }
  }
  return cleanAgentTopic((label ?? tool).replace(/\s+/g, ' '));
}
