import { useState } from "react";
import {
  AlertCircleIcon,
  ArrowDownIcon,
  ArrowUpIcon,
  PlusIcon,
  Trash2Icon,
  XIcon,
} from "lucide-react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Field,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { validateDefinition, type Definition } from "../contracts/polls";

export function PollEditor({
  initial,
  disabled,
  onSave,
}: {
  initial: Definition;
  disabled: boolean;
  onSave(definition: Definition): void;
}) {
  const [definition, setDefinition] = useState(initial);
  const [error, setError] = useState<string | null>(null);
  function question(
    index: number,
    update: Partial<Definition["questions"][number]>,
  ) {
    setDefinition((d) => ({
      ...d,
      questions: d.questions.map((q, i) =>
        i === index ? { ...q, ...update } : q,
      ),
    }));
  }
  function move<T>(items: T[], index: number, direction: number): T[] {
    const result = [...items];
    const other = index + direction;
    if (other >= 0 && other < result.length)
      [result[index], result[other]] = [result[other]!, result[index]!];
    return result;
  }
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        const problem = validateDefinition(definition);
        setError(problem);
        if (!problem) onSave(definition);
      }}
    >
      <fieldset
        disabled={disabled}
        className="flex max-w-3xl min-w-0 flex-col gap-6"
      >
        <Card>
          <CardHeader>
            <CardTitle>Poll details</CardTitle>
            <CardDescription>
              Up to 8 questions, with 2–6 options each. Titles: 160 UTF-8 bytes.
              Options: 96 bytes. Description: 512 bytes.
            </CardDescription>
          </CardHeader>
          <CardContent>
            <FieldGroup>
              <Field>
                <FieldLabel htmlFor="title">Poll title</FieldLabel>
                <Input
                  id="title"
                  name="title"
                  required
                  value={definition.title}
                  onChange={(e) =>
                    setDefinition((d) => ({ ...d, title: e.target.value }))
                  }
                />
              </Field>
              <Field>
                <FieldLabel htmlFor="description">
                  Description{" "}
                  <span className="font-normal text-muted-foreground">
                    (optional)
                  </span>
                </FieldLabel>
                <Textarea
                  id="description"
                  name="description"
                  rows={3}
                  value={definition.description}
                  onChange={(e) =>
                    setDefinition((d) => ({
                      ...d,
                      description: e.target.value,
                    }))
                  }
                />
              </Field>
            </FieldGroup>
          </CardContent>
        </Card>
        {definition.questions.map((q, index) => (
          <Card key={index} role="region" aria-label={`Question ${index + 1}`}>
            <CardHeader>
              <CardTitle>Question {index + 1}</CardTitle>
              <CardAction className="flex gap-1">
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  aria-label="Move up"
                  title="Move up"
                  disabled={index === 0}
                  onClick={() =>
                    setDefinition((d) => ({
                      ...d,
                      questions: move(d.questions, index, -1),
                    }))
                  }
                >
                  <ArrowUpIcon />
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  aria-label="Move down"
                  title="Move down"
                  disabled={index === definition.questions.length - 1}
                  onClick={() =>
                    setDefinition((d) => ({
                      ...d,
                      questions: move(d.questions, index, 1),
                    }))
                  }
                >
                  <ArrowDownIcon />
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon"
                  aria-label="Remove question"
                  title="Remove question"
                  onClick={() =>
                    setDefinition((d) => ({
                      ...d,
                      questions: d.questions.filter((_, i) => i !== index),
                    }))
                  }
                >
                  <Trash2Icon />
                </Button>
              </CardAction>
            </CardHeader>
            <CardContent>
              <FieldGroup>
                <Field>
                  <FieldLabel htmlFor={`question-${index}`}>
                    Question text
                  </FieldLabel>
                  <Input
                    id={`question-${index}`}
                    name={`question-${index}`}
                    required
                    value={q.title}
                    onChange={(e) => question(index, { title: e.target.value })}
                  />
                </Field>
                {q.options.map((option, optionIndex) => (
                  <Field key={optionIndex}>
                    <FieldLabel htmlFor={`option-${index}-${optionIndex}`}>
                      Option {optionIndex + 1}
                    </FieldLabel>
                    <div className="flex items-center gap-1">
                      <Input
                        id={`option-${index}-${optionIndex}`}
                        name={`option-${index}-${optionIndex}`}
                        required
                        value={option}
                        onChange={(e) =>
                          question(index, {
                            options: q.options.map((o, i) =>
                              i === optionIndex ? e.target.value : o,
                            ),
                          })
                        }
                      />
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        aria-label={`Move option ${optionIndex + 1} up`}
                        title="Move up"
                        disabled={optionIndex === 0}
                        onClick={() =>
                          question(index, {
                            options: move(q.options, optionIndex, -1),
                          })
                        }
                      >
                        <ArrowUpIcon />
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        aria-label={`Move option ${optionIndex + 1} down`}
                        title="Move down"
                        disabled={optionIndex === q.options.length - 1}
                        onClick={() =>
                          question(index, {
                            options: move(q.options, optionIndex, 1),
                          })
                        }
                      >
                        <ArrowDownIcon />
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        aria-label={`Remove option ${optionIndex + 1}`}
                        title="Remove"
                        disabled={q.options.length <= 2}
                        onClick={() =>
                          question(index, {
                            options: q.options.filter(
                              (_, i) => i !== optionIndex,
                            ),
                          })
                        }
                      >
                        <XIcon />
                      </Button>
                    </div>
                  </Field>
                ))}
                <Button
                  type="button"
                  variant="outline"
                  className="self-start"
                  disabled={q.options.length >= 6}
                  onClick={() =>
                    question(index, { options: [...q.options, ""] })
                  }
                >
                  <PlusIcon data-icon="inline-start" />
                  Add option
                </Button>
              </FieldGroup>
            </CardContent>
          </Card>
        ))}
        <Button
          type="button"
          variant="outline"
          className="self-start"
          disabled={definition.questions.length >= 8}
          onClick={() =>
            setDefinition((d) => ({
              ...d,
              questions: [...d.questions, { title: "", options: ["", ""] }],
            }))
          }
        >
          <PlusIcon data-icon="inline-start" />
          Add question
        </Button>
        {error ? (
          <Alert variant="destructive">
            <AlertCircleIcon />
            <AlertDescription>{error}</AlertDescription>
          </Alert>
        ) : null}
        <Button type="submit" className="self-start">
          Save draft
        </Button>
      </fieldset>
    </form>
  );
}
