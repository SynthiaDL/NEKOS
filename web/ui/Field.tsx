import { omit } from 'solid-js'
import type { JSX } from '@solidjs/web'
import styles from './Field.module.css'

export function Field(props: JSX.InputHTMLAttributes<HTMLInputElement>) {
  const rest = omit(props, 'class')
  return <input {...rest} class={[styles.control, props.class]}/>
}

export function Select(props: JSX.SelectHTMLAttributes<HTMLSelectElement>) {
  const rest = omit(props, 'class')
  return <select {...rest} class={[styles.control, props.class]}/>
}

export function TextArea(props: JSX.TextareaHTMLAttributes<HTMLTextAreaElement>) {
  const rest = omit(props, 'class')
  return <textarea {...rest} class={[styles.control, props.class]}/>
}
