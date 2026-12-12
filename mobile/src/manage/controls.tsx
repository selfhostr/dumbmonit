import { View } from 'react-native';
import { m } from '../i18n/messages';
import { space } from '../theme';
import { Chip, Field, FormField } from '../ui';

/** One-of-N control for any number of choices: wrapping chips, the chosen one carries a check. */
export function Choices({
  label,
  choices,
  value,
  onChange,
  hint,
  labelOf
}: {
  label: string;
  choices: string[];
  value: string;
  onChange: (value: string) => void;
  hint?: string;
  labelOf?: (choice: string) => string;
}) {
  return (
    <FormField label={label} hint={hint}>
      <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: space.sm }}>
        {choices.map((choice) => (
          <Chip key={choice} label={labelOf ? labelOf(choice) : choice} selected={choice === value} onPress={() => onChange(choice)} />
        ))}
      </View>
    </FormField>
  );
}

/** A secret input: never prefilled; when one is saved, blank means "keep it". */
export function SecretField({
  label,
  value,
  onChange,
  saved,
  required,
  error,
  hint,
  placeholder
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  saved: boolean;
  required?: boolean;
  error?: string | null;
  hint?: string;
  placeholder?: string;
}) {
  const note = saved && !value ? m.mobile_manage_secret_saved() : hint;
  return (
    <FormField label={required ? `${label} *` : label} error={error} hint={note}>
      <Field
        value={value}
        onChangeText={onChange}
        secureTextEntry
        autoComplete="off"
        textContentType="none"
        placeholder={saved && !value ? '••••••••' : placeholder}
      />
    </FormField>
  );
}
