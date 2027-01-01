import { useMutation } from "@tanstack/react-query";
import { useId } from "react";
import { queryClient } from "./api";

export function useSend<Input = void, Result = unknown>(
  change: (input: Input) => Promise<Result>,
  whenStillOnThePage?: (result: Result) => unknown,
) {
  const mutationKey = [useId()];
  const { mutate, isPending, error, reset } = useMutation({ mutationKey, mutationFn: change });
  function send(input: Input) {
    if (queryClient.isMutating({ mutationKey }) === 0) mutate(input, { onSuccess: whenStillOnThePage });
  }
  return { send, isPending, error, forget: reset };
}
