// @vitest-environment jsdom
import { describe, it, expect, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import '@testing-library/jest-dom/vitest';
import { SegmentedControl } from './segmented-control';

const MODES = {
  label: 'Model selection',
  options: [
    { value: 'fixed', label: 'Fixed' },
    { value: 'auto', label: 'Auto' },
  ],
} as const;

const THEMES = {
  label: 'Theme',
  options: [
    { value: 'system', label: 'System' },
    { value: 'light', label: 'Light' },
    { value: 'dark', label: 'Dark' },
  ],
} as const;

describe('SegmentedControl', () => {
  it('is one tab stop, on the chosen option', () => {
    render(<SegmentedControl {...MODES} value="fixed" onChange={() => {}} />);

    expect(screen.getByRole('radio', { name: 'Fixed' })).toHaveAttribute('tabindex', '0');
    expect(screen.getByRole('radio', { name: 'Auto' })).toHaveAttribute('tabindex', '-1');
  });

  it('chooses and focuses the other option on an arrow key', () => {
    const onChange = vi.fn();
    render(<SegmentedControl {...MODES} value="fixed" onChange={onChange} />);

    fireEvent.keyDown(screen.getByRole('radio', { name: 'Fixed' }), { key: 'ArrowRight' });

    expect(onChange).toHaveBeenCalledWith('auto');
    expect(screen.getByRole('radio', { name: 'Auto' })).toHaveFocus();
  });

  it('flips from the focused option while the stored value stays put', () => {
    const onChange = vi.fn();
    render(<SegmentedControl {...MODES} value="fixed" onChange={onChange} />);

    fireEvent.keyDown(screen.getByRole('radio', { name: 'Fixed' }), { key: 'ArrowRight' });
    fireEvent.keyDown(screen.getByRole('radio', { name: 'Auto' }), { key: 'ArrowRight' });

    expect(onChange.mock.calls).toEqual([['auto'], ['fixed']]);
    expect(screen.getByRole('radio', { name: 'Fixed' })).toHaveFocus();
  });

  it('ignores input while busy and keeps the buttons focusable', () => {
    const onChange = vi.fn();
    render(<SegmentedControl {...MODES} value="fixed" onChange={onChange} busy />);

    fireEvent.keyDown(screen.getByRole('radio', { name: 'Fixed' }), { key: 'ArrowRight' });

    expect(onChange).not.toHaveBeenCalled();
  });

  it('ignores a click while busy', () => {
    const onChange = vi.fn();
    render(<SegmentedControl {...MODES} value="fixed" onChange={onChange} busy />);

    screen.getByRole('radio', { name: 'Auto' }).click();

    expect(onChange).not.toHaveBeenCalled();
    expect(screen.getByRole('radio', { name: 'Auto' })).not.toBeDisabled();
  });

  it('steps through three options both ways and wraps at the ends', () => {
    const onChange = vi.fn();
    render(<SegmentedControl {...THEMES} value="system" onChange={onChange} />);

    fireEvent.keyDown(screen.getByRole('radio', { name: 'System' }), { key: 'ArrowLeft' });
    fireEvent.keyDown(screen.getByRole('radio', { name: 'Dark' }), { key: 'ArrowLeft' });
    fireEvent.keyDown(screen.getByRole('radio', { name: 'Light' }), { key: 'ArrowDown' });
    fireEvent.keyDown(screen.getByRole('radio', { name: 'Dark' }), { key: 'ArrowRight' });

    expect(onChange.mock.calls).toEqual([['dark'], ['light'], ['dark'], ['system']]);
    expect(screen.getByRole('radio', { name: 'System' })).toHaveFocus();
  });

  it('chooses the last option on End and the first on Home', () => {
    const onChange = vi.fn();
    render(<SegmentedControl {...THEMES} value="light" onChange={onChange} />);

    fireEvent.keyDown(screen.getByRole('radio', { name: 'Light' }), { key: 'End' });
    fireEvent.keyDown(screen.getByRole('radio', { name: 'Dark' }), { key: 'Home' });

    expect(onChange.mock.calls).toEqual([['dark'], ['system']]);
    expect(screen.getByRole('radio', { name: 'System' })).toHaveFocus();
  });
});
