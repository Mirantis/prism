import { describe, it, expect } from 'vitest';
import type { Workflow, WorkflowStep } from '@/types';
import { END_ID, bfsOrder, layoutWorkflow } from './workflow-layout';

function code(id: string, next: string[]): WorkflowStep {
  return { id, name: id, kind: 'code', code: 'return {};', next };
}

function agent(id: string, next: string[]): WorkflowStep {
  return { id, name: id, kind: 'agent', prompt: `Do ${id}`, next };
}

const routes = (workflow: Workflow) =>
  layoutWorkflow(workflow).edges.map(({ from, to, route, optional }) => ({ from, to, route, optional }));

describe('bfsOrder', () => {
  it('orders the steps breadth-first from the start, whatever order they are listed in', () => {
    const workflow: Workflow = {
      start: 'a',
      steps: [agent('d', []), code('b', ['d']), agent('c', ['d']), code('a', ['b', 'c'])],
    };
    expect(bfsOrder(workflow).map((step) => step.id)).toEqual(['a', 'b', 'c', 'd']);
  });

  it('lists a step a loop returns to once', () => {
    const workflow: Workflow = { start: 'a', steps: [code('a', ['b']), code('b', ['a', 'c']), agent('c', [])] };
    expect(bfsOrder(workflow).map((step) => step.id)).toEqual(['a', 'b', 'c']);
  });
});

describe('layoutWorkflow', () => {
  it('draws a link back to an earlier step, or to the step itself, as a loop', () => {
    const workflow: Workflow = { start: 'a', steps: [code('a', ['b']), code('b', ['a', 'b', 'c']), agent('c', [])] };
    expect(routes(workflow)).toEqual([
      { from: 'a', to: 'b', route: 'down', optional: false },
      { from: 'a', to: END_ID, route: 'forward', optional: true },
      { from: 'b', to: 'a', route: 'loop', optional: false },
      { from: 'b', to: 'b', route: 'loop', optional: false },
      { from: 'b', to: 'c', route: 'down', optional: false },
      { from: 'b', to: END_ID, route: 'forward', optional: true },
      { from: 'c', to: END_ID, route: 'down', optional: false },
    ]);
  });

  it('links a step without next steps to the end, and a code step that has some to the end as optional', () => {
    const workflow: Workflow = { start: 'fetch', steps: [code('fetch', ['summarize']), agent('summarize', [])] };
    expect(routes(workflow)).toEqual([
      { from: 'fetch', to: 'summarize', route: 'down', optional: false },
      { from: 'fetch', to: END_ID, route: 'forward', optional: true },
      { from: 'summarize', to: END_ID, route: 'down', optional: false },
    ]);
  });

  it('gives links that share rows separate lanes, so their lines do not overlap', () => {
    const workflow: Workflow = { start: 'a', steps: [code('a', ['b', 'c']), code('b', ['c']), agent('c', [])] };
    const { edges } = layoutWorkflow(workflow);
    const laneX = (from: string, to: string) =>
      edges.find((edge) => edge.from === from && edge.to === to)?.path.split(' ')[4];
    // a→c and a→end both pass b's row on the right side.
    expect(laneX('a', 'c')).not.toEqual(laneX('a', END_ID));
  });

  it('shows a task of one agent step as that step and the end', () => {
    const layout = layoutWorkflow({ start: 'instruction', steps: [{ ...agent('instruction', []), name: 'Instruction' }] });
    expect(layout.nodes.map((node) => node.step.name)).toEqual(['Instruction']);
    expect(layout.edges).toHaveLength(1);
    expect(layout.end.y).toBeGreaterThan(layout.nodes[0].y);
  });
});
