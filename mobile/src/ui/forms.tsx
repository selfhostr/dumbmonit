import type { ReactNode } from 'react';
import { Pressable, StyleSheet, Switch, View } from 'react-native';
import { radius, space, TAP, useTheme } from '../theme';
import { AppText, Field } from './primitives';

/** Label + control + hint/error, the shape every management form uses. */
export function FormField({
  label,
  hint,
  error,
  children
}: {
  label: string;
  hint?: string;
  error?: string | null;
  children: ReactNode;
}) {
  const { colors } = useTheme();
  return (
    <View style={{ gap: space.xs }}>
      <AppText variant="caption" muted>
        {label}
      </AppText>
      {children}
      {error ? (
        <AppText variant="caption" style={{ color: colors.crit }}>
          {error}
        </AppText>
      ) : hint ? (
        <AppText variant="caption" muted>
          {hint}
        </AppText>
      ) : null}
    </View>
  );
}

/** Text input wired as a form field. */
export function TextField(props: React.ComponentProps<typeof Field> & { error?: string | null; hint?: string }) {
  const { error, hint, label, ...rest } = props;
  return (
    <FormField label={label ?? ''} error={error} hint={hint}>
      <Field {...rest} />
    </FormField>
  );
}

export function SwitchRow({
  label,
  hint,
  value,
  onValueChange,
  disabled
}: {
  label: string;
  hint?: string;
  value: boolean;
  onValueChange: (value: boolean) => void;
  disabled?: boolean;
}) {
  const { colors } = useTheme();
  return (
    <View style={[styles.switchRow, { minHeight: TAP }]}>
      <View style={{ flex: 1, gap: 2 }}>
        <AppText>{label}</AppText>
        {hint ? (
          <AppText variant="caption" muted>
            {hint}
          </AppText>
        ) : null}
      </View>
      <Switch
        value={value}
        disabled={disabled}
        onValueChange={onValueChange}
        trackColor={{ true: colors.accent, false: colors.border }}
        accessibilityLabel={label}
      />
    </View>
  );
}

export interface Choice<T extends string> {
  value: T;
  label: string;
}

/** One-of-N control (segmented). The chosen option carries a check as well as the fill. */
export function Segmented<T extends string>({
  choices,
  value,
  onChange
}: {
  choices: Choice<T>[];
  value: T;
  onChange: (value: T) => void;
}) {
  const { colors } = useTheme();
  return (
    <View style={[styles.segmented, { borderColor: colors.border, backgroundColor: colors.surface }]}>
      {choices.map((choice) => {
        const selected = choice.value === value;
        return (
          <Pressable
            key={choice.value}
            accessibilityRole="button"
            accessibilityState={{ selected }}
            onPress={() => onChange(choice.value)}
            style={[styles.segment, { backgroundColor: selected ? colors.accent : 'transparent' }]}
          >
            <AppText variant="caption" style={{ color: selected ? colors.accentText : colors.text, fontWeight: selected ? '700' : '500' }}>
              {selected ? '✓ ' : ''}
              {choice.label}
            </AppText>
          </Pressable>
        );
      })}
    </View>
  );
}

const styles = StyleSheet.create({
  switchRow: { flexDirection: 'row', alignItems: 'center', gap: space.md },
  segmented: { flexDirection: 'row', borderWidth: 1, borderRadius: radius.md, overflow: 'hidden' },
  segment: { flex: 1, minHeight: TAP, alignItems: 'center', justifyContent: 'center', paddingHorizontal: space.xs }
});
