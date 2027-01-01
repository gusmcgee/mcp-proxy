import { useMutation } from "@tanstack/react-query";
import { useEffect } from "react";
import { Button } from "./button";

const COPIED_SHOWS_FOR = 2000;

export function useCopy(text: string, label: string) {
  const { mutate, error, isSuccess, reset } = useMutation({
    mutationFn: () =>
      navigator.clipboard.writeText(text).catch(() => {
        throw new Error("Your browser didn't allow that. Copy it by hand.");
      }),
  });
  useEffect(() => {
    if (!isSuccess) return;
    const timer = setTimeout(reset, COPIED_SHOWS_FOR);
    return () => clearTimeout(timer);
  }, [isSuccess, reset]);
  const button = (
    <Button variant="outline" className="min-w-19" onClick={() => mutate()}>
      {isSuccess ? "Copied" : label}
    </Button>
  );
  return { button, error };
}
