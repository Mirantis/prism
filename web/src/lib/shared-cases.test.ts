import { describe, expect, it } from 'vitest';
import { niceScale } from '@/components/chat/generated-ui/chart-scale';
import { formatShare } from './context-breakdown';
import { greetingFor } from './greeting';
// The Mac app's tests read the same file.
import cases from './shared-cases.json';
import { monthTotals, shortModel, withMentionNames } from './spending';
import { groupThreadsByDate } from './thread-groups';
import { threadDisplayName } from './thread-name';
import { layoutWorkflow } from './workflow-layout';
import type { PeriodSpend, Workflow } from '@/types';

describe('what the web UI and the Mac app both work out', () => {
  it.each(cases.greeting)('greets at $hour with $text', ({ hour, text }) => {
    expect(greetingFor(new Date(2026, 2, 10, hour))).toBe(text);
  });

  it.each(cases.threadGroup.cases)('puts $createdAt under $group', ({ createdAt, group }) => {
    expect(groupThreadsByDate([{ createdAt }], new Date(cases.threadGroup.now))[0]!.label).toBe(group);
  });

  it.each(cases.threadName)('names a conversation $name', ({ title, workspaceRoot, name }) => {
    expect(threadDisplayName({ title, workspaceRoot, createdAt: '2026-03-10T09:30:00' })).toBe(name);
  });

  it.each(cases.contextShare)('writes $tokens of $window as $text', ({ tokens, window, text }) => {
    expect(formatShare(tokens, window)).toBe(text);
  });

  it.each(cases.chartScale)('gives $values an axis from $min to $max', ({ values, ...scale }) => {
    const made = niceScale(values);
    expect(made.ticks).toEqual(scale.ticks);
    expect(made.min).toBeCloseTo(scale.min);
    expect(made.max).toBeCloseTo(scale.max);
  });

  it.each(cases.mentionNames)('reads $text as $name', ({ text, name }) => {
    expect(withMentionNames(text)).toBe(name);
  });

  it.each(cases.shortModel)('shortens $model to $name', ({ model, name }) => {
    expect(shortModel(model)).toBe(name);
  });

  it.each(cases.monthTotals)('compares the month with the same days of $totals.lastMonthStart', ({ days, totals }) => {
    const periods = Object.entries(days).map(([start, costUsd]) => ({ start, costUsd }) as PeriodSpend);
    expect(monthTotals(periods)).toEqual(totals);
  });

  it.each(cases.workflowLayout)('draws $name', ({ workflow, width, height, steps, edges }) => {
    const layout = layoutWorkflow(workflow as Workflow);
    expect({ width: layout.width, height: layout.height }).toEqual({ width, height });
    expect(layout.nodes.map((node) => node.step.id)).toEqual(steps);
    expect(layout.edges.map(({ from, to, optional, path }) => ({ from, to, optional, path }))).toEqual(edges);
  });
});
